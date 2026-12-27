//! Which file services are available on the host, and the exact arguments to pass its file manager.
use super::inside;
use crate::{calls, names, wire};

names! {
    pub enum FilePickRoute { None, Photos, Android, Linux, Panel }
    pub enum FileOpenStep { Refuse, CheckName, CheckHeader, CheckFile, Android, Desktop }
    pub enum FileThumbLoad { Skip, Wait, CheckCache, Inspect, Read, Generate, Absent }
    pub enum FileMediaSource { Blob, Web, File }
    pub enum FileMediaReply { Empty, Body, Error }
    pub enum FileFrameReader { Android, Apple, Player }
    pub enum FileExport { Unavailable, Browser, Android, Mac, Downloads }
}
wire! {
    pub struct FilePickPlan { pub route: FilePickRoute, pub most: i64, }
    pub struct FileDropTarget { pub count: u32, pub active: bool, }
    pub struct FileMediaDefaults {
        pub probe: u32,
        pub protocols: Vec<String>,
        pub limit_ms: u32,
        pub step_ms: u32,
        pub settle_ms: u32,
    }
    pub struct FilePlayerSetting { pub key: String, pub value: String, }
    pub struct FilePlayback { pub address: bool, pub settings: Vec<FilePlayerSetting>, }
    pub struct FileSystemHost<'a> {
        pub client: &'a str,
        pub web: bool,
        pub mac: bool,
        pub standalone: bool,
        pub browser_files: bool,
    }
    pub struct FileServices {
        pub pick: bool,
        pub pictures: bool,
        pub photos: bool,
        pub drop: bool,
        pub open: bool,
        pub share: bool,
        pub reveal: bool,
        pub android: bool,
        pub saving: FileExport,
    }
    pub struct FileLaunch {
        pub program: String,
        pub args: Vec<String>,
    }
    pub struct FileOpener<'a> {
        pub windows: bool,
        pub linux: bool,
        pub explorer: &'a str,
        pub powershell: &'a str,
        pub uri: &'a str,
    }
}

fn launch(program: &str, args: &[&str]) -> FileLaunch {
    FileLaunch { program: program.into(), args: args.iter().map(|arg| (*arg).into()).collect() }
}

// Explorer treats a slash as a switch and commas outside quotes as separators.
// Only a comma without a space needs explicit quoting. Keep the full trusted
// executable paths supplied by the host. PowerShell recognizes curly quotes too.
fn explorer(host: &FileOpener<'_>, path: &str, reveal: bool) -> FileLaunch {
    let path = path.replace('/', "\\");
    let switch = "/select,";
    if !path.contains(',') || path.contains(' ') {
        return if reveal { launch(host.explorer, &[switch, &path]) } else { launch(host.explorer, &[&path]) };
    }
    let mut argument = String::new();
    if reveal {
        argument.push_str(switch);
    }
    argument.push('"');
    for ch in path.chars() {
        if matches!(ch, '\'' | '\u{2018}'..='\u{201b}') {
            argument.push(ch);
        }
        argument.push(ch);
    }
    argument.push('"');
    let command = format!("Start-Process '{}' -ArgumentList '{argument}'", host.explorer);
    launch(host.powershell, &["-NoProfile", "-NonInteractive", "-Command", &command])
}

calls! {
    now {
        pub fn files_media_defaults() -> FileMediaDefaults {
            FileMediaDefaults { probe: inside::PIECE as u32, protocols: vec!["file".into()], limit_ms: 25000, step_ms: 8000, settle_ms: 400 }
        }
        pub fn files_media_source(path: &str) -> FileMediaSource {
            if path.starts_with("blob:") { FileMediaSource::Blob }
            else if inside::transport(path).is_some() { FileMediaSource::Web }
            else { FileMediaSource::File }
        }
        pub fn files_media_playable(kind: u32) -> bool {
            inside::playable(kind)
        }
        pub fn files_playback(path: &str, kind: u32) -> FilePlayback {
            let transport = inside::transport(path);
            let settings = inside::settings(transport, kind).into_iter().map(|(key, value)| FilePlayerSetting { key: key.into(), value }).collect();
            FilePlayback { address: transport.is_some(), settings }
        }
        pub fn files_media_range(from: i64, length: i64) -> String {
            format!("bytes={from}-{}", from.saturating_add(length).saturating_sub(1))
        }
        /// A server that answered with the entire file can supply the first
        /// piece only. Do not interpret its prefix as an arbitrary later piece.
        pub fn files_media_reply(status: i64, from: i64) -> FileMediaReply {
            match status {
                416 => FileMediaReply::Empty,
                200 if from > 0 => FileMediaReply::Empty,
                200 | 206 => FileMediaReply::Body,
                _ => FileMediaReply::Error,
            }
        }
        pub fn files_frame_readers(android: bool, mac: bool, ios: bool, windows: bool, linux: bool) -> Vec<FileFrameReader> {
            use FileFrameReader::*;
            if android { vec![Android] }
            else if ios { vec![Apple] }
            else if mac { vec![Apple, Player] }
            else if windows || linux { vec![Player] }
            else { vec![] }
        }
        /// Microseconds, including half of a very short or odd-length clip.
        pub fn files_frame_at(length: i64) -> i64 {
            if length <= 0 { return 1_000_000; }
            (length / 10).clamp((length / 2).min(1_000_000), 60_000_000)
        }
        /// Preserve the older desktop precedence, including empty variables.
        /// Ask for a system temporary directory only if neither is set.
        pub fn files_download_folder(profile: Option<&str>, home: Option<&str>, temp: Option<&str>, separator: &str) -> Option<String> {
            let root = profile.or(home).or(temp)?;
            Some(format!("{root}{separator}Downloads"))
        }
        pub fn files_pick_plan(most: Option<i64>, photos: bool, android: bool, web: bool, linux: bool) -> FilePickPlan {
            use FilePickRoute::*;
            let most = most.unwrap_or(50);
            let route = if most < 1 { None } else if photos { Photos } else if android { Android } else if !web && linux { Linux } else { Panel };
            FilePickPlan { route, most }
        }
        /// Do not even open the header if either name already identifies a
        /// program. Android opens content addresses, not necessarily local files.
        pub fn files_open_step(enabled: bool, android: bool, named: Option<bool>, program: Option<bool>, regular: Option<bool>) -> FileOpenStep {
            use FileOpenStep::*;
            match (enabled, named, program, android, regular) {
                (false, ..) | (_, Some(true), ..) => Refuse,
                (_, None, ..) => CheckName,
                (_, _, None, ..) => CheckHeader,
                (_, _, Some(true), ..) => Refuse,
                (_, _, _, true, _) => Android,
                (_, _, _, _, None) => CheckFile,
                (_, _, _, _, Some(true)) => Desktop,
                _ => Refuse,
            }
        }
        pub fn files_revealed(status: i64, windows: bool) -> bool {
            windows || status == 0
        }
        pub fn files_drop_target(count: u32, on: bool) -> FileDropTarget {
            let count = if on { count.saturating_add(1) } else { count.saturating_sub(1) }.min(1 << 20);
            FileDropTarget { count, active: count > 0 }
        }
        /// Remembering a miss saves a filesystem probe on every row build.
        /// Check the in-memory download map only when there was an earlier miss.
        pub fn files_thumb_lookup(kind: u32, size: i64, pending: bool, browser: bool, absent: bool, cached: Option<bool>) -> FileThumbLoad {
            use FileThumbLoad::*;
            if !super::device::files_thumb_local(kind, size) { return Skip; }
            if pending { return Wait; }
            if browser || absent && cached == Some(false) { return Skip; }
            if absent && cached.is_none() { CheckCache } else { Inspect }
        }
        pub fn files_thumb_read(on_disk: bool, local: bool) -> FileThumbLoad {
            if on_disk { FileThumbLoad::Read } else if local { FileThumbLoad::Generate } else { FileThumbLoad::Absent }
        }
        pub fn files_thumb_path(root: &str, id: &str) -> String {
            format!("{root}/{id}.thumb.png")
        }
        pub fn files_thumb_keep(tried: bool, made: bool) -> bool {
            tried || made
        }
        pub fn files_services(host: FileSystemHost<'_>) -> FileServices {
            let desktop = host.client == "desktop";
            let android = host.client == "android";
            let photos = host.client == "iphone" && host.standalone;
            let browser = host.web && host.browser_files;
            let mac = !host.web && host.mac;
            let pick = desktop || android || browser;
            FileServices {
                pick, pictures: pick || photos, photos, drop: mac || browser, open: !host.web, share: android || mac,
                reveal: desktop, android,
                saving: if !pick { FileExport::Unavailable }
                    else if browser { FileExport::Browser }
                    else if android { FileExport::Android }
                    else if mac { FileExport::Mac }
                    else { FileExport::Downloads },
            }
        }
        /// A dot at the beginning of a filename doesn't introduce a suffix.
        pub fn files_export_name(name: &str, copy: i64) -> String {
            if copy <= 1 { return name.into() }
            let start = name.rfind('.').filter(|n| *n > 0).unwrap_or(name.len());
            format!("{} ({copy}){}", &name[..start], &name[start..])
        }
        pub fn files_launch(path: &str, reveal: bool, host: FileOpener<'_>) -> Vec<FileLaunch> {
            if host.windows {return vec![explorer(&host, path, reveal)]}
            if !reveal {return vec![launch(if host.linux {"xdg-open"} else {"open"}, &[path])]}
            if !host.linux {return vec![launch("open", &["-R",path])]}
            // A comma would split the URI in dbus-send's list.
            let uri = format!("array:string:{}",host.uri.replace(',',"%2C"));
            let folder = &path[..path.rfind('/').map_or(0,|i|i+1)];
            vec![
                launch("dbus-send", &["--session", "--print-reply", "--dest=org.freedesktop.FileManager1",
                    "--type=method_call", "/org/freedesktop/FileManager1", "org.freedesktop.FileManager1.ShowItems", &uri, "string:"]),
                launch("xdg-open", &[folder]),
            ]
        }
    }
}

#[cfg(test)]
mod media_tests {
    use super::*;

    #[test]
    fn media_ranges_and_held_player_match_the_recorded_platform_answers() {
        use FileMediaReply::*;
        for (status, head, middle) in [(200, Body, Empty), (206, Body, Body), (416, Empty, Empty), (404, Error, Error), (301, Error, Error)] {
            assert_eq!(files_media_reply(status, 0), head);
            assert_eq!(files_media_reply(status, 19), middle);
        }
        assert_eq!(files_media_range(19, 4), "bytes=19-22");
        assert_eq!([0, 1, 2, 3].map(files_media_playable), [true, true, false, false]);
        for (path, protocol) in [("p", "file"), ("http://localhost", "http,tcp"), ("https://localhost", "https,tls,tcp"), ("blob:a", "file")] {
            let plan = files_playback(path, 0);
            assert_eq!(plan.address, protocol != "file");
            assert_eq!(plan.settings[0].key, "demuxer-lavf-o");
            let expected = format!(
                "strict=experimental,enable_drefs=0,protocol_whitelist=[{protocol}],format_whitelist=[mov,mp4,matroska,webm,avi,flv,asf,mpeg,\
                 mpegts,mpegvideo,gif,ogg,wav,w64,aiff,caf,mp3,aac,flac,ac3,eac3,dts,amr,au,ape,wv,tta,srt,ass,webvtt,microdvd,subviewer,sami,sup,vobsub]"
            );
            assert_eq!(plan.settings[0].value, expected);
            assert_eq!(plan.settings[1].value, "mkv");
            assert_eq!(files_playback(path, 1).settings[1].value, "lavf");
            assert_eq!(plan.settings[4].value, "no");
            assert_eq!(plan.settings[5].value, "no");
        }
        assert_eq!(files_media_source("blob:a"), FileMediaSource::Blob);
        assert_eq!(files_media_source("HTTP://localhost"), FileMediaSource::File);
        assert_eq!(files_media_source("https://localhost"), FileMediaSource::Web);
    }

    #[test]
    fn video_frame_uses_the_recorded_reader_fallback_and_microsecond_rounding() {
        use FileFrameReader::*;
        assert_eq!(files_frame_readers(true, false, false, false, false), [Android]);
        assert_eq!(files_frame_readers(false, true, false, false, false), [Apple, Player]);
        assert_eq!(files_frame_readers(false, false, true, false, false), [Apple]);
        assert_eq!(files_frame_readers(false, false, false, false, true), [Player]);
        assert!(files_frame_readers(false, false, false, false, false).is_empty());
        for (length, at) in [
            (-1, 1_000_000),
            (0, 1_000_000),
            (1, 0),
            (9, 4),
            (1_200_001, 600_000),
            (1_999_999, 999_999),
            (2_000_000, 1_000_000),
            (5_000_000, 1_000_000),
            (150_000_000, 15_000_000),
            (2_700_000_000, 60_000_000),
        ] {
            assert_eq!(files_frame_at(length), at);
        }
        let defaults = files_media_defaults();
        assert_eq!((defaults.limit_ms, defaults.step_ms, defaults.settle_ms, defaults.probe), (25000, 8000, 400, 65536));
    }
}

#[cfg(test)]
mod service_tests {
    use super::*;

    #[test]
    fn downloads_prefer_the_user_profile_then_home_and_finally_a_temporary_directory() {
        let folder = |profile, home, temp| files_download_folder(profile, home, temp, "/");
        assert_eq!(folder(Some("windows"), Some("mac"), None).as_deref(), Some("windows/Downloads"));
        assert_eq!(folder(None, Some("unix"), None).as_deref(), Some("unix/Downloads"));
        assert_eq!(folder(Some(""), Some("mac"), None).as_deref(), Some("/Downloads"));
        assert!(folder(None, None, None).is_none());
        assert_eq!(folder(None, None, Some("tmp")).as_deref(), Some("tmp/Downloads"));
    }

    #[test]
    fn the_platform_does_not_touch_a_disabled_or_visibly_executable_file() {
        use FileOpenStep::*;
        assert_eq!(files_open_step(false, false, None, None, None), Refuse);
        assert_eq!(files_open_step(true, true, None, None, None), CheckName);
        assert_eq!(files_open_step(true, false, Some(true), None, None), Refuse);
        assert_eq!(files_open_step(true, false, Some(false), None, None), CheckHeader);
        assert_eq!(files_open_step(true, true, Some(false), Some(true), None), Refuse);
        assert_eq!(files_open_step(true, true, Some(false), Some(false), None), Android);
        assert_eq!(files_open_step(true, false, Some(false), Some(false), None), CheckFile);
        assert_eq!(files_open_step(true, false, Some(false), Some(false), Some(false)), Refuse);
        assert_eq!(files_open_step(true, false, Some(false), Some(false), Some(true)), Desktop);
        assert!(files_revealed(1, true));
        assert!(!files_revealed(1, false));
        assert_eq!(files_drop_target(0, false), FileDropTarget { count: 0, active: false });
        assert_eq!(files_drop_target(1 << 20, true).count, 1 << 20);
        assert_eq!(files_pick_plan(None, false, false, false, true).most, 50);
        assert_eq!(files_pick_plan(Some(0), true, false, false, false).route, FilePickRoute::None);
    }

    #[test]
    fn a_thumbnail_miss_can_be_retried_once_the_download_arrives() {
        use FileThumbLoad::*;
        let kind = super::super::Kind::Video as u32;
        assert_eq!(files_thumb_lookup(kind, 7, false, true, false, None), Skip);
        assert_eq!(files_thumb_lookup(kind, 7, true, true, false, None), Wait);
        assert_eq!(files_thumb_lookup(kind, 7, false, false, true, None), CheckCache);
        assert_eq!(files_thumb_lookup(kind, 7, false, false, true, Some(false)), Skip);
        assert_eq!(files_thumb_lookup(kind, 7, false, false, true, Some(true)), Inspect);
        assert_eq!(files_thumb_read(true, false), Read);
        assert_eq!(files_thumb_read(false, true), Generate);
        assert_eq!(files_thumb_read(false, false), Absent);
        assert!(files_thumb_keep(true, false));
        assert!(!files_thumb_keep(false, false));
    }
}
