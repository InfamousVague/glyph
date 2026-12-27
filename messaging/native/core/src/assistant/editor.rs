//! The editor a model works with. It reaches only what is in the folder of the person's code, wherever a link in it leads.
use super::tools::{OUTPUT, cut};
use super::turns::{shown, text};
use crate::json::Json;
use std::fs;
use std::io::Error;
use std::path::Path;

/// The largest PDF a model is shown, and the largest file that is opened as text.
const PDF: u64 = 8 << 20;
const TEXT: u64 = 32 << 20;
/// The most names of a folder.
const NAMES: usize = 500;

/// The endings of the pictures that a model can be shown, some of them only once they are made another kind.
pub const PICTURES: [&str; 10] = ["png", "jpg", "jpeg", "gif", "webp", "heic", "heif", "bmp", "tif", "tiff"];

/// What it brought.
#[derive(Debug, PartialEq)]
pub enum Edited {
    /// Words, or a PDF and words.
    Shown(Json),
    /// The picture at this path is to be made ready and shown, with a few words.
    Picture(String),
    /// What the model is told that is wrong.
    Failed(String),
}

/// Does what a model asks for in the folder at `root`.
pub fn edit(root: &str, input: &Json) -> Edited {
    let of = |key| input.get_text(key).unwrap_or_default();
    let Some((path, real)) = inside(root, &of("path")) else {
        let words = format!("That path is outside {root}, the folder of the code. Only files in it can be read or changed here.");
        return Edited::Failed(words);
    };
    let file = File { path: &path, real: &real };
    let done = match &*of("command") {
        "view" => return file.view(input).unwrap_or_else(Edited::Failed),
        "create" => file.create(&of("file_text")),
        "str_replace" => file.replace(&of("old_str"), &of("new_str")),
        "insert" => file.insert(input.get("insert_line").and_then(Json::int), &of("insert_text")),
        other => Err(format!("The editor has no command \"{other}\".")),
    };
    done.map_or_else(Edited::Failed, |words| Edited::Shown(words.into()))
}

/// A path in the folder: as it is written, and where it is with every link followed. None for one that is, or leads,
/// anywhere else. Its parts are told by `/`: on Windows, where `\` parts them too, one with that in it is refused.
#[cfg(not(windows))]
fn inside(root: &str, path: &str) -> Option<(String, String)> {
    if path.is_empty() || path.contains('\0') {
        return None;
    }
    let whole = if path.starts_with('/') { path.into() } else { format!("{root}/{path}") };
    let mut parts = Vec::new();
    for part in whole.split('/').filter(|it| !it.is_empty() && *it != ".") {
        if part == ".." {
            parts.pop()?;
        } else {
            parts.push(part);
        }
    }
    let clean = format!("/{}", parts.join("/"));
    // As much of it as there is may lead elsewhere. The rest is still to be made.
    let there = (0..=parts.len()).rev().find(|end| fs::symlink_metadata(format!("/{}", parts[..*end].join("/"))).is_ok())?;
    let real = |path: &Path| fs::canonicalize(path).ok()?.to_str().map(str::to_owned);
    let mut out = real(Path::new(&format!("/{}", parts[..there].join("/"))))?;
    for part in &parts[there..] {
        out = format!("{}/{part}", out.trim_end_matches('/'));
    }
    let root = real(Path::new(root)).unwrap_or_else(|| root.into());
    let is_in = out == root || out.strip_prefix(&root).is_some_and(|rest| rest.starts_with('/'));
    is_in.then_some((clean, out))
}

#[cfg(windows)]
use inside_drive as inside;

// On Windows canonical paths can carry a verbatim drive or share prefix. Keep
// it intact for filesystem operations and use '/' only in the editor's reply.
#[cfg(any(windows, test))]
fn inside_drive(root: &str, path: &str) -> Option<(String, String)> {
    use std::path::Component;
    if path.is_empty() || path.contains(['\0', '\\']) {
        return None;
    }
    let root = Path::new(root);
    let path = Path::new(path);
    let relative = if path.is_absolute() { path.strip_prefix(root).ok()? } else { path };
    let mut parts = Vec::new();
    for component in relative.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop()?;
            }
            Component::Normal(name) if !name.to_str()?.contains(':') => parts.push(name),
            _ => return None,
        }
    }
    let mut clean = root.to_path_buf();
    let base = fs::canonicalize(root).ok()?;
    let mut out = base.clone();
    for part in parts {
        clean.push(part);
        out.push(part);
        match fs::symlink_metadata(&out) {
            Ok(_) => {
                out = fs::canonicalize(out).ok()?;
                if !out.starts_with(&base) {
                    return None;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }
    }
    Some((clean.to_str()?.replace('\\', "/"), out.to_str()?.into()))
}

struct File<'a> {
    /// As the model is told it, and where it is.
    path: &'a str,
    real: &'a str,
}

impl File<'_> {
    fn view(&self, input: &Json) -> Result<Edited, String> {
        let path = self.path;
        if Path::new(self.real).is_dir() {
            return Ok(Edited::Shown(self.names()?.into()));
        }
        let size = self.size()?;
        let ending = Path::new(path).extension().and_then(|it| it.to_str()).unwrap_or_default().to_lowercase();
        if PICTURES.contains(&&*ending) {
            return Ok(Edited::Picture(self.real.into()));
        }
        if ending == "pdf" {
            let no = || format!("The PDF at {path} is over {} MB, or isn't one; read its text with bash (pdftotext) instead.", PDF >> 20);
            return Ok(Edited::Shown(vec![pdf(self.real).ok_or_else(no)?, text(&format!("The PDF at {path}."))].into()));
        }
        let all = self.text(size)?;
        let lines: Vec<_> = all.trim_start_matches('\u{feff}').lines().collect();
        let range = input.get("view_range").and_then(Json::list).unwrap_or_default();
        let (from, to) = match range {
            [Json::Int(from), Json::Int(to)] => {
                (usize::try_from(*from).unwrap_or(0), if *to == -1 { lines.len() } else { usize::try_from(*to).unwrap_or(0) })
            }
            _ => (1, lines.len()),
        };
        let numbered = lines.iter().enumerate().take(to).skip(from.saturating_sub(1)).map(|(at, line)| format!("{}\t{line}", at + 1));
        let shown = numbered.collect::<Vec<_>>().join("\n");
        Ok(Edited::Shown(if shown.is_empty() { "(empty file)".into() } else { cut(&shown, OUTPUT).into() }))
    }

    fn names(&self) -> Result<String, String> {
        let all = fs::read_dir(self.real).map_err(|it| self.failed(&it))?.flatten();
        let names = all.map(|it| (it.file_name().to_string_lossy().into_owned(), it.path().is_dir())).filter(|it| !it.0.starts_with('.'));
        let mut names: Vec<_> = names.map(|(name, is_folder)| if is_folder { name + "/" } else { name }).take(NAMES).collect();
        names.sort_by(|a, b| crate::text::units::order(a, b));
        Ok(if names.is_empty() { "(empty folder)".into() } else { names.join("\n") })
    }

    fn create(&self, words: &str) -> Result<String, String> {
        let parent = Path::new(self.real).parent().unwrap_or(Path::new("/"));
        fs::create_dir_all(parent).and_then(|()| fs::write(self.real, words)).map_err(|it| self.failed(&it))?;
        Ok(format!("Wrote {}.", self.path))
    }

    fn replace(&self, old: &str, new: &str) -> Result<String, String> {
        let (path, all) = (self.path, self.text(self.size()?)?);
        let next = old.chars().next().map(char::len_utf8).ok_or("old_str is empty.")?;
        let at = all.find(old).ok_or_else(|| format!("old_str was not found in {path}."))?;
        if all[at + next..].contains(old) {
            return Err(format!("old_str is in {path} more than once; give more of the text around it."));
        }
        fs::write(self.real, format!("{}{new}{}", &all[..at], &all[at + old.len()..])).map_err(|it| self.failed(&it))?;
        Ok(format!("Changed {path}."))
    }

    /// Puts lines in after so many. The lines that are there stay as they are.
    fn insert(&self, after: Option<i64>, words: &str) -> Result<String, String> {
        let all = self.text(self.size()?)?;
        let lines: Vec<_> = all.split_inclusive('\n').collect();
        let after = after.and_then(|it| usize::try_from(it).ok()).filter(|it| *it <= lines.len());
        let after = after.ok_or_else(|| format!("insert_line must be from 0 to {}.", lines.len()))?;
        let mut out = lines[..after].concat();
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(words);
        if !words.is_empty() && !words.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&lines[after..].concat());
        fs::write(self.real, out).map_err(|it| self.failed(&it))?;
        Ok(format!("Inserted into {}.", self.path))
    }

    fn size(&self) -> Result<u64, String> {
        let file = fs::metadata(self.real).ok().filter(fs::Metadata::is_file);
        file.map(|it| it.len()).ok_or_else(|| format!("There is no file at {}.", self.path))
    }

    fn text(&self, size: u64) -> Result<String, String> {
        if size > TEXT {
            return Err(format!("{} is over {} MB; look into it with bash.", self.path, TEXT >> 20));
        }
        let bytes = fs::read(self.real).map_err(|it| self.failed(&it))?;
        let size = bytes.len();
        String::from_utf8(bytes).map_err(|_| format!("{} is not text ({size} bytes); look into it with bash.", self.path))
    }

    fn failed(&self, error: &Error) -> String {
        format!("Error: {} ({}).", error.kind(), self.path)
    }
}

/// The PDF at a path as a model is shown it. None where it is none, or too large.
pub fn pdf(path: &str) -> Option<Json> {
    if fs::metadata(path).ok()?.len() > PDF {
        return None;
    }
    let bytes = fs::read(path).ok().filter(|it| it.starts_with(b"%PDF-"))?;
    Some(shown("document", "application/pdf", &bytes))
}

#[cfg(all(test, windows))]
#[test]
fn editor_uses_the_windows_folder_for_existing_and_new_files() {
    let dir = std::env::temp_dir().join(format!("uplink-editor-drive-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let root = dir.to_str().unwrap();
    let file = "sub/note.txt";
    let action = crate::json!({"command": "create", "path": file, "file_text": "hello"});
    assert!(matches!(edit(root, &action), Edited::Shown(_)));
    assert_eq!(fs::read_to_string(dir.join(file)).unwrap(), "hello");
    let absolute = format!("{}/{file}", root.replace('\\', "/"));
    let read = inside(root, &absolute).unwrap();
    assert_eq!(read.0, absolute);
    assert_eq!(fs::read_to_string(read.1).unwrap(), "hello");
    assert_eq!(inside(root, "sub/../sub/note.txt"), inside(root, file));
    for path in ["../out", "sub/../../out", "/outside", r"sub\file", "sub/C:/outside", "file:stream"] {
        assert!(inside(root, path).is_none(), "{path}");
    }
    fs::remove_dir_all(dir).unwrap();
}

#[cfg(all(test, unix))]
mod tests {
    use super::super::tests::recorded;
    use super::*;
    use std::os::unix::fs::symlink;

    /// A folder of its own, taken away with all in it at the end.
    struct Folder(String);
    impl Folder {
        fn new(name: &str) -> Self {
            let base = std::env::temp_dir().join(format!("uplink-editor-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&base);
            fs::create_dir_all(base.join("code")).unwrap();
            Self(fs::canonicalize(&base).unwrap().to_str().unwrap().into())
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn drive_editor_checks_existing_links_before_creating_descendants() {
        let base = Folder::new("drive-links");
        let root = &format!("{}/code", base.0);
        fs::create_dir(format!("{root}/sub")).unwrap();
        symlink(format!("{root}/sub"), format!("{root}/alias")).unwrap();
        symlink(&base.0, format!("{root}/outside")).unwrap();
        symlink(format!("{root}/missing"), format!("{root}/broken")).unwrap();
        let (shown, real) = inside_drive(root, "alias/new/file").unwrap();
        assert_eq!(shown, format!("{root}/alias/new/file"));
        assert_eq!(real, format!("{root}/sub/new/file"));
        for path in ["outside/new", "broken/new", "../new", "a/../../new", r"a\new", "a/C:/new", "a:stream"] {
            assert!(inside_drive(root, path).is_none(), "{path}");
        }
    }

    #[test]
    fn files_are_shown_and_changed_as_they_were_and_none_outside() {
        let base = Folder::new("replay");
        let root = &format!("{}/code", base.0);
        fs::write(format!("{}/secret.txt", base.0), "not yours").unwrap();
        fs::create_dir_all(format!("{root}/dir/deep")).unwrap();
        fs::create_dir(format!("{root}/none")).unwrap();
        let files: [(&str, &[u8]); 5] =
            [("a.txt", b"one\ntwo\r\nthree\n"), ("bytes.bin", &[255, 254, 0, 1]), ("empty.txt", b""), (".hidden", b"h"), ("bad.pdf", b"no pdf")];
        files.iter().for_each(|(name, bytes)| fs::write(format!("{root}/{name}"), bytes).unwrap());
        for (to, name) in [(base.0.as_str(), "out"), ("/nowhere/at/all", "gone"), (&format!("{root}/dir"), "in")] {
            symlink(to, format!("{root}/{name}")).unwrap();
        }
        let here = |it: &Json| Json::read(&it.to_string().replace("ROOT", root)).unwrap();
        for row in recorded("editor").rows() {
            let (done, was) = (edit(root, &here(row.nth(0))), here(row.nth(1)));
            let expected = if row.is_at(2) { Edited::Failed(was.str().unwrap().into()) } else { Edited::Shown(was) };
            assert_eq!(done, expected, "{row}");
        }
        for (name, was) in recorded("editor files").members() {
            let is = fs::read_to_string(format!("{root}/{name}")).unwrap();
            assert_eq!(is.replace("\r\n", "\n"), was.str().unwrap(), "{name}");
        }
        // A line that was not touched keeps the end it had.
        assert!(fs::read_to_string(format!("{root}/a.txt")).unwrap().contains("two\r\n"));
        assert!(!Path::new(&format!("{}/evil.txt", base.0)).exists());
    }

    #[test]
    fn a_picture_is_made_ready_by_the_host_and_a_large_file_is_not_opened() {
        let base = Folder::new("sizes");
        let root = &format!("{}/code", base.0);
        let view = |name: &str| edit(root, &crate::json!({"command": "view", "path": name}));
        fs::write(format!("{root}/a.PNG"), "x").unwrap();
        assert_eq!(view("a.PNG"), Edited::Picture(format!("{root}/a.PNG")));
        fs::File::create(format!("{root}/large")).unwrap().set_len(TEXT + 1).unwrap();
        assert_eq!(view("large"), Edited::Failed(format!("{root}/large is over 32 MB; look into it with bash.")));
        fs::write(format!("{root}/a.pdf"), "%PDF-1").unwrap();
        let Edited::Shown(it) = view("a.pdf") else { panic!() };
        assert_eq!(it.nth(0), &shown("document", "application/pdf", b"%PDF-1"));
        fs::File::create(format!("{root}/b.pdf")).unwrap().set_len(PDF + 1).unwrap();
        assert!(matches!(view("b.pdf"), Edited::Failed(_)));
    }
}
