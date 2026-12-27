//! What a file that is said to be a video or a sound really is, read from the file itself before any player has it. Whoever
//! sends one writes its name and its type, and players go by neither: a list of addresses with a film's name would be
//! taken for a playlist, and every address in it asked for.

/// What was found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Inside {
    /// MKV and WebM, for which the player has a reader of its own.
    Matroska,
    /// Another container or a plain stream of pictures or sound.
    Media,
    /// Nothing known here. It isn't played, though another app may know it.
    Unknown,
    /// Words, such as a playlist; or a film whose header says that its pictures are in another file or at an address. It isn't
    /// played, nor offered to another app, which might go and fetch them.
    Elsewhere,
}

/// How much of the beginning is looked at: past where the third packet of an MPEG stream starts.
const LOOK: usize = 4096;
/// A file is read in pieces of this many bytes, and this many of them are held.
pub(super) const PIECE: i64 = 64 * 1024;
const PIECES: usize = 8;
/// How deep the boxes of a film's header may lie in one another. A film's own go to five.
const DEEPEST: u32 = 32;

/// Only single-file formats are allowed. A playlist could otherwise ask the
/// player to read unrelated local files or fetch an address of the sender's.
const FORMATS: &str = "mov,mp4,matroska,webm,avi,flv,asf,mpeg,mpegts,mpegvideo,gif,ogg,wav,w64,aiff,caf,mp3,aac,flac,ac3,eac3,dts,amr,au,ape,wv,tta,\
    srt,ass,webvtt,microdvd,subviewer,sami,sup,vobsub";

pub(super) fn playable(kind: u32) -> bool {
    kind == Inside::Matroska as u32 || kind == Inside::Media as u32
}

pub(super) fn transport(path: &str) -> Option<&'static str> {
    if path.starts_with("https://") {
        Some("https,tls,tcp")
    } else if path.starts_with("http://") {
        Some("http,tcp")
    } else {
        None
    }
}

/// Hold every demuxer to the source supplied by the application. Ignore
/// external MP4 references, linked MKV chapters and adjacent cover art.
pub(super) fn settings(transport: Option<&str>, kind: u32) -> [(&'static str, String); 6] {
    let protocols = transport.unwrap_or("file");
    let input = format!("strict=experimental,enable_drefs=0,protocol_whitelist=[{protocols}],format_whitelist=[{FORMATS}]");
    [
        ("demuxer-lavf-o", input),
        ("demuxer", if kind == Inside::Matroska as u32 { "mkv" } else { "lavf" }.into()),
        ("audio-demuxer", "lavf".into()),
        ("sub-demuxer", "lavf".into()),
        ("ordered-chapters", "no".into()),
        ("cover-art-auto", "no".into()),
    ]
}

/// A file, by whoever can read some bytes of it: from a place, at most so many, and fewer only at its end.
struct File<R> {
    read: R,
    held: Vec<(i64, Vec<u8>)>,
}

/// What the file is that `read` reads. None where it can't be read.
pub fn inside(read: impl FnMut(i64, usize) -> Option<Vec<u8>>) -> Option<Inside> {
    let mut file = File { read, held: Vec::new() };
    let mut at = 0;
    let mut head = file.at(0, LOOK)?;
    let mut sound = false;
    // A sound's tag comes before the sound, and players look past it, so a playlist may stand behind one.
    for _ in 0..8 {
        let tag = tag_length(&head);
        if tag == 0 {
            break;
        }
        sound = true;
        at += tag;
        head = file.at(at, LOOK)?;
    }
    // The room some programs leave after a tag, or before a sound with none.
    sound |= head.len() > 16 && head[..16].iter().all(|c| *c == 0);
    if sound {
        for _ in 0..64 {
            if head.is_empty() || head.iter().any(|c| *c != 0) {
                break;
            }
            at += head.len() as i64;
            head = file.at(at, LOOK)?;
        }
        if let Some(room) = head.iter().position(|c| *c != 0).filter(|it| *it > 0) {
            head = file.at(at + room as i64, LOOK)?;
        }
    }
    if head.is_empty() {
        return Some(Inside::Unknown);
    }
    if is_list(&head) {
        return Some(Inside::Elsewhere);
    }
    // Before any other kind, whatever it begins with: the first box of a film may read as another kind's beginning.
    if let Some(film) = file.film()? {
        return Some(film);
    }
    Some(match () {
        () if !sound && is_film(&head) => Inside::Unknown,
        () if head.starts_with(b"\x1a\x45\xdf\xa3") => Inside::Matroska,
        () if is_container(&head) || frame(&head, 0) > 0 || has_frames(&head) => Inside::Media,
        () => Inside::Unknown,
    })
}

fn says(head: &[u8], from: usize, word: &[u8]) -> bool {
    head.get(from..).is_some_and(|it| it.starts_with(word))
}

fn number(bytes: &[u8]) -> i64 {
    bytes.iter().fold(0, |all, it| all << 8 | i64::from(*it))
}

fn is_letter(c: u8) -> bool {
    matches!(c, 9..=13 | 32..=126 | 128..)
}

/// Whether it is words, or begins with a line of them, as every list does. Whatever may follow, no container does: each has a
/// length or a mark in it that no words have.
fn is_list(head: &[u8]) -> bool {
    let letters = letters(head);
    if letters.iter().take(512).all(|c| is_letter(*c)) {
        return true;
    }
    // Known by their name: the size of a GIF or the length of a long film can read as words.
    if is_container(head) || is_film(head) {
        return false;
    }
    let from = letters.iter().take_while(|c| matches!(c, 9..=13 | 32)).count();
    let line: Vec<_> = letters[from..].iter().take(512).take_while(|c| !matches!(c, 10 | 13)).collect();
    // Seven, as in "#EXTM3U", and only plain ones: a sound cut from a longer one begins with anything.
    line.len() >= 7 && line.iter().all(|c| is_letter(**c) && **c < 127)
}

/// A letter at a time: past the mark some programs begin words with, and, where each is written with two bytes, with 0 for
/// any but a plain one.
fn letters(head: &[u8]) -> Vec<u8> {
    if let Some(rest) = head.strip_prefix(b"\xef\xbb\xbf") {
        return rest.to_vec();
    }
    let (low, high) = (head.starts_with(b"\xff\xfe"), head.starts_with(b"\xfe\xff"));
    let body = &head[if low || high { 2 } else { 0 }..];
    let zeros = |side: usize| body.len() >= 14 && (0..14).step_by(2).all(|i| body[i + side] == 0 && body[i + 1 - side] != 0);
    let side = match () {
        () if low || (!high && zeros(1)) => 1,
        () if high || zeros(0) => 0,
        () => return head.to_vec(),
    };
    body.as_chunks::<2>().0.iter().map(|pair| if pair[side] == 0 { pair[1 - side] } else { 0 }).collect()
}

/// How long an ID3 tag at the start is, with its own ten bytes and its footer; 0 where there is none.
fn tag_length(head: &[u8]) -> i64 {
    match head {
        [b'I', b'D', b'3', version, minor, flags, length @ ..] if *version != 0xff && *minor != 0xff && length.len() >= 4 => {
            if length[..4].iter().any(|c| *c > 127) {
                return 0;
            }
            let length = length[..4].iter().fold(0, |all, it| all << 7 | i64::from(*it));
            10 + length + if flags & 0x10 == 0 { 0 } else { 10 }
        }
        _ => 0,
    }
}

/// Whether it begins a container that has a name or a mark of its own, MP4's family and Matroska aside.
fn is_container(head: &[u8]) -> bool {
    let begins = |all: &[&[u8]]| all.iter().any(|it| head.starts_with(it));
    let holds = |all: &[&[u8]]| all.iter().any(|it| says(head, 8, it));
    let packets = |first: usize, step: usize| head.len() > first + 2 * step && (0..3).all(|n| head[first + n * step] == 0x47);
    // WAV and AVI with their long forms; AIFF.
    (begins(&[b"RIFF", b"RF64", b"RIFX"]) && holds(&[b"WAVE", b"AVI "]))
        || (begins(&[b"FORM"]) && holds(&[b"AIFF", b"AIFC"]))
        || begins(&[b"riff\x2e\x91\xcf\x11", b"OggS", b"fLaC", b"caff", b".snd", b"MAC ", b"wvpk", b"TTA1", b"#!AMR\n", b"#!AMR-WB\n"])
        // Windows Media; Flash; Dolby's; DTS in each of its four orders; a disc's MPEG and a stream of pictures alone; a GIF.
        || begins(&[b"\x30\x26\xb2\x75\x8e\x66\xcf\x11", b"FLV\x01", b"\x0b\x77", b"GIF8", b"\0\0\x01\xba", b"\0\0\x01\xb3"])
        || begins(&[b"\x7f\xfe\x80\x01", b"\xfe\x7f\x01\x80", b"\x1f\xff\xe8\0", b"\xff\x1f\0\xe8"])
        // A broadcast's packets each begin with a G, a camera's four bytes further on.
        || packets(0, 188)
        || packets(4, 192)
}

/// The length of the MP3 or AAC frame that begins at `i`; 0 where none does.
fn frame(head: &[u8], i: usize) -> usize {
    let Some(&[first, second, third, fourth, fifth, sixth]) = head.get(i..).and_then(|it| it.first_chunk()) else { return 0 };
    if first != 0xff || second & 0xe0 != 0xe0 {
        return 0;
    }
    // AAC's own frames have their length written in them.
    if second & 0xf6 == 0xf0 {
        let length = usize::from(fourth & 3) << 11 | usize::from(fifth) << 3 | usize::from(sixth) >> 5;
        return if (third >> 2) & 15 < 13 && length > 7 { length } else { 0 };
    }
    // An MP3's follows from how many bits and samples a second it says it has.
    let (version, layer) = ((second >> 3) & 3, 4 - ((second >> 1) & 3));
    let (rate, hertz) = (usize::from(third >> 4), usize::from((third >> 2) & 3));
    if version == 1 || layer == 4 || matches!(rate, 0 | 15) || hertz == 3 {
        return 0;
    }
    let one = version == 3;
    let kbits: [usize; 14] = match (one, layer) {
        (true, 1) => [32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448],
        (true, 2) => [32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384],
        (true, _) => [32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320],
        (false, 1) => [32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256],
        (false, _) => [8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160],
    };
    let bits = 1000 * kbits[rate - 1];
    let samples = [44_100, 48_000, 32_000][hertz]
        / if one {
            1
        } else if version == 2 {
            2
        } else {
            4
        };
    let pad = usize::from((third >> 1) & 1);
    match layer {
        1 => (12 * bits / samples + pad) * 4,
        3 if !one => 72 * bits / samples + pad,
        _ => 144 * bits / samples + pad,
    }
}

/// Whether frames begin a little way in, as in a sound cut from a longer one: one, and another right where it ends.
fn has_frames(head: &[u8]) -> bool {
    (0..head.len()).any(|i| {
        let length = frame(head, i);
        length > 0 && frame(head, i + length) > 0
    })
}

/// Whether it begins an MP4, a MOV or one of their family: a box, by its length and its name.
fn is_film(head: &[u8]) -> bool {
    let names: [&[u8]; 9] = [b"ftyp", b"moov", b"mdat", b"wide", b"free", b"skip", b"pnot", b"styp", b"uuid"];
    head.len() >= 8 && !(2..8).contains(&number(&head[..4])) && names.iter().any(|it| says(head, 4, it))
}

/// One box of an MP4: its name, where what is in it begins, and where it ends; none where the file does.
#[derive(Clone, Copy)]
struct Part {
    name: [u8; 4],
    inside: i64,
    end: Option<i64>,
}

enum Next {
    Part(Part),
    None,
    /// Its length can't be, so what follows it can't be found, though some player may find it.
    Senseless,
}

impl<R: FnMut(i64, usize) -> Option<Vec<u8>>> File<R> {
    fn at(&mut self, from: i64, length: usize) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        while out.len() < length {
            let at = from.checked_add(out.len() as i64)?;
            let (number, skip) = (at / PIECE, (at % PIECE) as usize);
            let held = match self.held.iter().position(|it| it.0 == number) {
                Some(at) => self.held.remove(at),
                None => (number, (self.read)(number * PIECE, PIECE as usize)?),
            };
            let piece = &held.1;
            let end = (skip + length - out.len()).min(piece.len());
            let is_last = piece.len() < PIECE as usize || skip >= end;
            out.extend(piece.get(skip..end).unwrap_or_default());
            self.held.push(held);
            if self.held.len() > PIECES {
                self.held.remove(0);
            }
            if is_last {
                break;
            }
        }
        Some(out)
    }

    /// The box at a place, in one that ends at `within`.
    fn part(&mut self, at: i64, within: Option<i64>) -> Option<Next> {
        if within.is_some_and(|it| at + 8 > it) {
            return Some(Next::None);
        }
        let head = self.at(at, 16)?;
        if head.len() < 8 {
            return Some(Next::None);
        }
        let (mut length, mut own) = (number(&head[..4]), 8);
        if length == 1 {
            // A long length, in the eight bytes after the name. No file is as long as the first two could say.
            if head.len() < 16 || head[8] != 0 || head[9] != 0 {
                return Some(Next::Senseless);
            }
            (length, own) = (number(&head[8..16]), 16);
        }
        if length != 0 && length < own {
            return Some(Next::Senseless);
        }
        let end = if length == 0 { within } else { Some(within.map_or(at + length, |it| it.min(at + length))) };
        Some(Next::Part(Part { name: [head[4], head[5], head[6], head[7]], inside: at + own, end }))
    }

    /// What a film's header says, read as far as where its pictures and sound are; none where it has no header. One with more
    /// boxes than are looked at, or with a senseless one, is not played: what is behind them isn't known.
    fn film(&mut self) -> Option<Option<Inside>> {
        let mut at = 0;
        for _ in 0..64 {
            let part = match self.part(at, None)? {
                Next::Part(it) => it,
                Next::None => return Some(None),
                Next::Senseless => break,
            };
            // Players go by the first.
            if &part.name == b"moov" {
                return Some(Some(self.wrong_in(part, false, 0, &mut 2000)?.unwrap_or(Inside::Media)));
            }
            let Some(end) = part.end else { return Some(None) };
            at = end;
        }
        Some(Some(Inside::Unknown))
    }

    /// Why a film's header, or a part of one, can't be gone by: it names another file, or it can't be read to its end, so that
    /// it might. None where neither is so. `left` is how many boxes may still be looked at: a header that is nothing but
    /// boxes, or lies `deep` in one another, is taken for one that names another.
    fn wrong_in(&mut self, part: Part, places: bool, deep: u32, left: &mut u32) -> Option<Option<Inside>> {
        let mut at = part.inside;
        loop {
            let inner = match self.part(at, part.end)? {
                Next::Part(it) => it,
                Next::None => return Some(None),
                Next::Senseless => return Some(Some(Inside::Unknown)),
            };
            if *left == 0 || deep > DEEPEST {
                return Some(Some(Inside::Elsewhere));
            }
            *left -= 1;
            let wrong = match &inner.name {
                // A list of other films to choose from, and a header packed small, which can't be looked into as it stands.
                b"rmra" | b"cmov" => Some(Inside::Elsewhere),
                b"trak" | b"mdia" | b"minf" | b"dinf" => self.wrong_in(inner, false, deep + 1, left)?,
                b"dref" => self.wrong_in(Part { inside: inner.inside + 8, ..inner }, true, deep + 1, left)?,
                // Where a track's data is: in this file, where the last of its marks says so, or where the rest says.
                b"url " | b"urn " | b"alis" | b"rsrc" if places => {
                    let length = inner.end.map_or(68, |it| (it - inner.inside).clamp(0, 68));
                    let said = self.at(inner.inside, length as usize)?;
                    let is_away = said.len() > 4 && said[3] & 1 == 0 && said[4..].iter().any(|c| *c != 0);
                    is_away.then_some(Inside::Elsewhere)
                }
                _ => None,
            };
            let Some(end) = inner.end.filter(|_| wrong.is_none()) else { return Some(wrong) };
            at = end;
        }
    }
}
