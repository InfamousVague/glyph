//! What a file is by its name and by its first bytes: which kind it is shown as, and whether opening it would run something.
use super::lower;
pub(super) use crate::signed::size;
use crate::text::is_gap;

/// In the order a list sorted by type has them.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Kind {
    Image,
    Video,
    Audio,
    Pdf,
    Doc,
    Sheet,
    Slides,
    Archive,
    Code,
    Text,
    Other,
}

impl Kind {
    pub const ALL: [Self; 11] =
        [Self::Image, Self::Video, Self::Audio, Self::Pdf, Self::Doc, Self::Sheet, Self::Slides, Self::Archive, Self::Code, Self::Text, Self::Other];
}

/// What follows the last dot of a name, in small letters. Empty for a name that only begins or ends with one.
pub fn ending(name: &str) -> String {
    name.rsplit_once('.').filter(|(before, _)| !before.is_empty()).map_or_else(String::new, |(_, it)| lower(it))
}

impl Kind {
    /// By the name's ending where it is known, and else by the type: that is often missing, or says nothing.
    pub fn of(name: &str, mime: &str) -> Self {
        Self::by_ending(&ending(name)).unwrap_or_else(|| Self::by_type(&lower(mime)))
    }

    fn by_ending(ending: &str) -> Option<Self> {
        Some(match ending {
            "jpg" | "jpeg" | "png" | "apng" | "gif" | "webp" | "heic" | "heif" | "bmp" | "svg" | "tif" | "tiff" | "avif" | "ico" => Self::Image,
            "mp4" | "mov" | "m4v" | "mkv" | "webm" | "avi" | "3gp" | "wmv" => Self::Video,
            "mp3" | "m4a" | "aac" | "wav" | "flac" | "ogg" | "oga" | "opus" | "aiff" | "aif" | "amr" | "mid" | "midi" => Self::Audio,
            "pdf" => Self::Pdf,
            "doc" | "docx" | "odt" | "rtf" | "pages" | "epub" => Self::Doc,
            "xls" | "xlsx" | "ods" | "csv" | "tsv" | "numbers" => Self::Sheet,
            "ppt" | "pptx" | "odp" | "key" => Self::Slides,
            "zip" | "rar" | "7z" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "dmg" | "iso" | "apk" | "pkg" => Self::Archive,
            "dart" | "js" | "mjs" | "ts" | "tsx" | "jsx" | "py" | "rb" | "go" | "rs" | "java" | "kt" | "kts" | "swift" | "c" | "h" | "cc" | "cpp"
            | "hpp" | "cs" | "php" | "sh" | "zsh" | "bash" | "ps1" | "sql" | "html" | "htm" | "css" | "scss" | "json" | "yaml" | "yml" | "toml"
            | "xml" | "gradle" | "lua" | "r" | "scala" | "vue" | "svelte" => Self::Code,
            "txt" | "md" | "markdown" | "log" | "ini" | "cfg" | "conf" | "srt" | "vtt" => Self::Text,
            _ => return None,
        })
    }

    fn by_type(mime: &str) -> Self {
        let has = |all: &[&str]| all.iter().any(|it| mime.contains(it));
        match mime {
            _ if mime.starts_with("image/") => Self::Image,
            _ if mime.starts_with("video/") => Self::Video,
            _ if mime.starts_with("audio/") => Self::Audio,
            "application/pdf" => Self::Pdf,
            _ if has(&["zip", "compressed", "tar"]) => Self::Archive,
            _ if has(&["spreadsheet", "excel"]) => Self::Sheet,
            _ if has(&["presentation", "powerpoint"]) => Self::Slides,
            _ if has(&["word", "opendocument.text"]) => Self::Doc,
            _ if mime.starts_with("text/") => Self::Text,
            _ => Self::Other,
        }
    }

    /// Whether the app shows one itself: a picture, a film or a sound, or words.
    pub fn is_shown(self) -> bool {
        matches!(self, Self::Image | Self::Video | Self::Audio | Self::Text | Self::Code)
    }
}

/// Whether the app draws it as a picture: no SVG, and a HEIC only where the device reads them (`heic`).
pub fn is_drawn(name: &str, mime: &str, heic: bool) -> bool {
    let (ending, mime) = (ending(name), lower(mime));
    let is = |endings: &[&str], types: &[&str]| endings.contains(&&*ending) || (ending.is_empty() && types.iter().any(|it| mime.starts_with(it)));
    Kind::of(name, &mime) == Kind::Image && !is(&["svg"], &["image/svg"]) && (heic || !is(&["heic", "heif"], &["image/heic", "image/heif"]))
}

/// The endings of what runs, installs or changes how a computer is set up as it is opened, or opens something elsewhere.
const RUNS: &str = "\
app appex bundle command terminal tool workflow wflow action caction shortcut scpt scptd applescript osascript osax \
pkg mpkg dist kext dext systemextension prefpane plugin qlgenerator mdimporter saver service component xpc safariextz wdgt \
mobileconfig configprofile provisionprofile dmg sparseimage sparsebundle smi dc42 udif ndif cdr toast xip \
webloc fileloc inetloc ftploc afploc vncloc nwloc networkconnect \
exe com pif scr cpl dll ocx drv sys efi fon msi msp mst msu msix msixbundle appx appxbundle appinstaller application \
appref-ms appcontent-ms gadget vsix vsto xbap ppkg \
bat cmd js jse mjs cjs vb vbe vbs vbscript ws wsc wsf wsh wsb sct shb shs hta chm hlp its job msc reg inf ins isp rdp \
ps1 ps1xml ps2 ps2xml psc1 psc2 psd1 psm1 psdm1 pssc cdxml msh msh1 msh2 mshxml msh1xml msh2xml ahk au3 a3x \
diagcab diagcfg diagpkg perfmoncfg msrcincident xrm-ms grp prf theme themepack deskthemepack cab \
lnk url website scf xnk library-ms search-ms searchconnector-ms settingcontent-ms desklink mapimail mydocs zfsendtotarget \
osdx printerexport webpnp \
xll xla xlam wll ppa ppam iqy slk ade adp accde accdr mda mdb mde udl mad maf mag mam maq mar mas mat mau mav maw \
docm dotm xlsm xlsb xltm pptm potm ppsm sldm iso img vhd vhdx \
run bin out elf so ko x86 x86_64 appimage deb rpm udeb snap flatpak flatpakref flatpakrepo desktop kdelnk autorun timer \
plasmoid shar \
sh bash zsh csh tcsh ksh dash fish py pyc pyo pyw pyz pyzw pl rb rbw tcl lua jar jnlp class \
apk xapk apks apkm aab";

/// Office's old kinds, whose ending is how one with macros begins too. Shortened or not, they are opened.
const OFFICE: [&str; 7] = ["doc", "dot", "xls", "xlt", "ppt", "pot", "pps"];

/// Marks that are drawn as nothing, and the gaps Windows takes for them.
fn is_unseen(c: char) -> bool {
    matches!(c, '\0'..=' ' | '\u{7f}'..='\u{a0}' | '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}')
        || matches!(c, '\u{2060}'..='\u{206f}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}')
}

/// The ending by which opening a file of this name would run something; none for one that is only shown. It is read as the
/// systems read it and not as it looks: without dots, gaps and unseen marks at its end; each part of its own at a `:` or a
/// `,`, where Windows may stop; as a program where it names a class of Windows' (`{…`), or is the start of a longer one
/// that was shortened to three letters (`SETTIN~1.SET`).
pub fn program_ending(name: &str) -> Option<String> {
    let last = name.rsplit(['/', '\\']).next()?;
    last.split([':', ',']).find_map(|part| {
        let is_dropped = |c| c == '.' || is_unseen(c) || matches!(c, '\u{2000}'..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}');
        let (before, ending) = part.trim_end_matches(is_dropped).rsplit_once('.')?;
        let ending = lower(&ending.chars().filter(|c| !is_unseen(*c)).collect::<String>());
        let runs = |fits: &dyn Fn(&str) -> bool| RUNS.split(' ').any(fits);
        let is_shortened = || {
            let digits = before.trim_end_matches(|c: char| c.is_ascii_digit());
            digits.len() < before.len() && digits.ends_with('~') && ending.len() == 3 && !OFFICE.contains(&&*ending)
        };
        let is_program = runs(&|it| it == ending) || ending.starts_with('{') || (is_shortened() && runs(&|it| it.starts_with(&*ending)));
        is_program.then_some(ending)
    })
}

/// The ending a file that was sent as `name` is kept under (`.pdf`): letters and digits alone, ten at most.
pub fn kept_ending(name: &str) -> &str {
    let at = name.rfind('.').filter(|at| (1..=10).contains(&(name.len() - at - 1)));
    at.map(|at| &name[at..]).filter(|it| it[1..].bytes().all(|c| c.is_ascii_alphanumeric())).unwrap_or_default()
}

/// Whether Linux knows a file by this ending. Where it doesn't, it goes by the first bytes.
pub fn is_known(name: &str) -> bool {
    Kind::by_ending(&ending(name)).is_some() && !["conf", "cfg", "ini", "vue", "svelte", "kts"].contains(&&*ending(name))
}

/// Whether a file that begins with `head` is a program, a script, a package, or a link that starts one. Where its ending is
/// known to be another kind's, words alone don't make it one.
pub fn starts_as_program(head: &[u8], known: bool) -> bool {
    let is_binary = || head.iter().take(64).any(|c| *c < 32 && !matches!(c, 9 | 10 | 13));
    if head.starts_with(b"MZ") && (!known || is_binary()) {
        return true;
    }
    let sure: [&[u8]; 9] = [
        b"\x7fELF",
        b"\xfe\xed\xfa\xce",
        b"\xfe\xed\xfa\xcf",
        b"\xce\xfa\xed\xfe",
        b"\xcf\xfa\xed\xfe",
        b"\xca\xfe\xba\xbe",
        b"L\0\0\0\x01\x14\x02\0",
        b"!<arch>\ndebian",
        b"\xed\xab\xee\xdb",
    ];
    if known || sure.iter().any(|it| head.starts_with(it)) {
        return sure.iter().any(|it| head.starts_with(it));
    }
    let is_java = head.starts_with(b"PK\x03\x04") && head.get(30..).is_some_and(|it| it.starts_with(b"META-INF/"));
    let is_link = |line: &[u8]| {
        let gaps = line.iter().take_while(|c| is_gap(char::from(**c))).count();
        [&b"[Desktop Entry]"[..], b"[Flatpak Ref]", b"[Flatpak Repo]"].iter().any(|it| line[gaps..].starts_with(it))
    };
    head.starts_with(b"#!") || head.starts_with(b"\xef\xbb\xbf#!") || is_java || head.split(|c| matches!(c, b'\n' | b'\r')).any(is_link)
}
