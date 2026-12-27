//! Desktop devices report CPU counters and run a chooser or process. Keep
//! elapsed time in microseconds so short pauses still hit the same boundary.
use crate::{calls, names, wire};

const SECOND: i64 = 1_000_000;
const PROBE: i64 = 2 * SECOND;
const PICTURES: &str = "*.png *.apng *.jpg *.jpeg *.gif *.webp *.heic *.bmp *.mp4 *.mov *.mkv *.webm";

names! {
    pub enum DeskMiniStep { Stay, Skip, Ask, Restore, Entered }
    pub enum DeskVoiceStep { Resume, Absent, Open }
}

wire! {
    pub struct DeskCpuTicks {
        pub busy: i64,
        pub total: i64,
    }
    pub struct DeskCpuState {
        pub previous: Option<DeskCpuTicks>,
        pub at: i64,
        pub busy: bool,
        pub retry: Option<i64>,
    }
    pub struct DeskCpuPoll {
        pub read: bool,
        pub delay: Option<i64>,
    }
    pub struct DeskProbe {
        pub scheme: String,
        pub path: String,
        pub connect: u32,
        pub timeout: u32,
    }
    pub struct DeskTool {
        pub program: String,
        pub args: Vec<String>,
    }
    pub struct DeskPrivate {
        pub command: DeskTool,
        pub bundles: Vec<String>,
    }
}

fn picker(multiple: bool, pictures: bool, home: Option<&str>) -> Vec<DeskTool> {
    let mut zenity = vec!["--file-selection".to_owned()];
    if multiple {
        zenity.extend(["--multiple".into(), "--separator=\n".into()]);
    }
    zenity.push("--title=Choose files".into());
    let mut kde = vec!["--getopenfilename".to_owned(), home.unwrap_or(".").to_owned()];
    if pictures {
        zenity.push(format!("--file-filter=Pictures and videos | {PICTURES}"));
        kde.push(format!("Pictures and videos ({PICTURES})"));
    }
    if multiple {
        kde.extend(["--multiple".into(), "--separate-output".into()]);
    }
    kde.extend(["--title".into(), "Choose files".into()]);
    vec![DeskTool { program: "zenity".into(), args: zenity }, DeskTool { program: "kdialog".into(), args: kde }]
}

fn private_mac(url: &str, home: Option<&str>) -> Vec<DeskPrivate> {
    // Keep Firefox first. Some Chromium sign-ins are tied to the browser.
    let home = home.unwrap_or("null");
    [
        ("Firefox", "--private-window"),
        ("Google Chrome", "--incognito"),
        ("Microsoft Edge", "--inprivate"),
        ("Brave Browser", "--incognito"),
        ("Vivaldi", "--incognito"),
    ]
    .into_iter()
    .map(|(app, flag)| {
        let bundle = format!("/Applications/{app}.app");
        DeskPrivate {
            command: DeskTool { program: "open".into(), args: ["-na", app, "--args", flag, url].map(str::to_owned).into() },
            bundles: vec![bundle.clone(), format!("{home}{bundle}")],
        }
    })
    .collect()
}

fn private_win(url: &str, local: Option<&str>, programs: Option<&str>, programs86: Option<&str>) -> Vec<DeskPrivate> {
    let local = local.unwrap_or_default();
    let programs = programs.unwrap_or(r"C:\Program Files");
    let programs86 = programs86.unwrap_or(r"C:\Program Files (x86)");
    let chrome = r"Google\Chrome\Application\chrome.exe";
    let edge = r"Microsoft\Edge\Application\msedge.exe";
    [
        (programs, r"Mozilla Firefox\firefox.exe", "--private-window"),
        (programs, chrome, "--incognito"),
        (local, chrome, "--incognito"),
        (programs, r"BraveSoftware\Brave-Browser\Application\brave.exe", "--incognito"),
        (programs86, edge, "--inprivate"),
        (programs, edge, "--inprivate"),
    ]
    .into_iter()
    .map(|(root, exe, flag)| DeskPrivate {
        command: DeskTool { program: format!(r"{root}\{exe}"), args: vec![flag.into(), url.into()] },
        bundles: vec![],
    })
    .collect()
}

calls! {
    now {
        /// Poll before touching OS counters. Repeated polls borrow the same delay.
        pub fn desk_cpu_poll(state:Option<DeskCpuState>,now:i64,ready:i64) -> DeskCpuPoll {
            if now < ready { return DeskCpuPoll { read:false, delay:Some(ready.wrapping_sub(now)) } }
            if let Some(s)=state {
                let age=now.wrapping_sub(s.at);
                if s.previous.is_some() && age<PROBE {
                    return DeskCpuPoll { read:false, delay:s.retry.map(|delay|delay.wrapping_sub(age)) }
                }
            }
            DeskCpuPoll { read:true,delay:None }
        }
        /// Two usable samples are needed. Keep the busy latch across gaps and read errors.
        pub fn desk_cpu_sample(state:Option<DeskCpuState>,now:i64,ticks:Option<DeskCpuTicks>) -> DeskCpuState {
            let mut busy=state.as_ref().is_some_and(|s|s.busy);
            let retry=ticks.as_ref().and_then(|next|{
                let Some(previous)=state.filter(|s| now.wrapping_sub(s.at)<=15*SECOND).and_then(|s|s.previous) else{return Some(PROBE)};
                let total=next.total.wrapping_sub(previous.total);
                let used=next.busy.wrapping_sub(previous.busy);
                if total<=0 || used<0 || used>total {return Some(PROBE)}
                busy=used as f64 / total as f64 >= if busy {0.30} else {0.40};
                busy.then_some(8*SECOND)
            });
            DeskCpuState {previous:ticks,at:now,busy,retry}
        }
        /// The host's URI keeps its own percent escapes, authority, query and fragment.
        pub fn desk_probe(scheme:&str,host:&str,path:&str) -> Option<DeskProbe> {
            if host.is_empty(){return None}
            let scheme=match scheme {"ws"=>"http","wss"=>"https",_=>return None};
            let path=if path.ends_with('/') {path.into()} else {format!("{path}/")};
            Some(DeskProbe {scheme:scheme.into(),path,connect:4,timeout:5})
        }
        pub fn desk_restart(executable:&str,mac:bool) -> Option<DeskTool> {
            if !mac {return Some(DeskTool {program:executable.into(),args:vec![]})}
            let at=executable.find(".app/").filter(|at|*at>0)?;
            Some(DeskTool {program:"open".into(),args:vec!["-n".into(),executable[..at+4].into()]})
        }
        pub fn desk_private_windows(system:&str,url:&str,home:Option<&str>,local:Option<&str>,programs:Option<&str>,other:Option<&str>) -> Vec<DeskPrivate> {
            match system {
                "macos"=>private_mac(url,home),
                "windows"=>private_win(url,local,programs,other),
                _=>vec![],
            }
        }
        pub fn desk_picker(most:i64,pictures:bool,home:Option<&str>) -> Vec<DeskTool> {
            if most<1 {return vec![]}
            picker(most>1,pictures,home)
        }
        /// A cancellation or error from an installed chooser ends the selection.
        /// Preserve every space in a file name, even next to a newline.
        pub fn desk_selection(status:i64,stdout:&str) -> Vec<String> {
            if status!=0 {return vec![]}
            stdout.split('\n').filter(|s|!s.is_empty()).map(str::to_owned).collect()
        }
        pub fn desk_mini_supported(system:&str,web:bool,desktop:bool,calls:bool) -> bool {
            !web && desktop && calls && matches!(system,"macos"|"windows")
        }
        pub fn desk_mini_step(active:bool,busy:bool,available:bool,calling:bool,accepted:Option<bool>) -> DeskMiniStep {
            use DeskMiniStep::*;
            match accepted {
                Some(false)=>Skip,Some(true) if !calling=>Restore,Some(true)=>Entered,
                None if active=>Stay,None if busy || !available || !calling=>Skip,None=>Ask,
            }
        }
        pub fn desk_voice_step(current:Option<i64>,part:i64,bytes:i64) -> DeskVoiceStep {
            if current==Some(part) {DeskVoiceStep::Resume} else if bytes==0 {DeskVoiceStep::Absent} else {DeskVoiceStep::Open}
        }
        pub fn desk_voice_progress(elapsed:i64) -> bool {elapsed>=120_000}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_windows_and_busy_hysteresis() {
        let mut state = None;
        for (ms, used, total, delay, read) in [
            (0, 0, 0, Some(3000), false),
            (3000, 0, 1, Some(2000), true),
            (4500, 0, 1, Some(500), false),
            (5000, 39, 101, None, true),
            (6999, 40, 102, None, false),
            (7000, 79, 201, Some(8000), true),
            (7001, 80, 202, Some(7999), false),
            (9000, 109, 301, Some(8000), true),
            (11000, 138, 401, None, true),
            (26000, 238, 501, Some(8000), true),
            (41001, 239, 601, Some(2000), true),
            (43001, 238, 600, Some(2000), true),
            (45001, 0, -1, None, true),
            (45002, 0, 0, Some(2000), true),
        ] {
            let now = ms * 1000;
            let poll = desk_cpu_poll(state.clone(), now, 3 * SECOND);
            assert_eq!(poll.read, read);
            let actual = if poll.read {
                let next = desk_cpu_sample(state, now, (total >= 0).then_some(DeskCpuTicks { total, busy: used }));
                let retry = next.retry;
                state = Some(next);
                retry
            } else {
                poll.delay
            };
            assert_eq!(actual, delay.map(|d: i64| d * 1000));
        }
    }

    #[test]
    fn private_windows_and_linux_chooser_order() {
        let mac = desk_private_windows("macos", "url", Some("/home"), None, None, None);
        assert_eq!(mac[0].command.args, ["-na", "Firefox", "--args", "--private-window", "url"]);
        assert_eq!(mac[4].bundles[1], "/home/Applications/Vivaldi.app");
        let windows = desk_private_windows("windows", "url", None, None, None, None);
        assert_eq!(windows[0].command.program, r"C:\Program Files\Mozilla Firefox\firefox.exe");
        assert_eq!(windows[4].command.program, r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe");
        assert!(desk_private_windows("linux", "url", None, None, None, None).is_empty());
        assert!(desk_picker(0, false, None).is_empty());
        let one = desk_picker(1, true, None);
        assert_eq!(one[0].program, "zenity");
        assert_eq!(one[1].program, "kdialog");
        assert_eq!(one[1].args[1], ".");
        assert!(one.iter().all(|choice| choice.args.iter().any(|arg| arg.contains("*.apng"))));
        let many = desk_picker(50, false, Some("/test home"));
        assert_eq!(many[0].args[2], "--separator=\n");
        assert_eq!(many[1].args[3], "--separate-output");
        assert!(desk_selection(1, "path").is_empty());
        assert_eq!(desk_selection(0, "a \n\n b\n"), ["a ", " b"]);
    }

    #[test]
    fn launch_player_and_call_window() {
        let probe = desk_probe("wss", "host", "/x").unwrap();
        assert_eq!(probe.scheme, "https");
        assert_eq!(probe.path, "/x/");
        assert!(desk_probe("http", "host", "").is_none());
        assert!(desk_probe("wss", "", "/").is_none());
        assert_eq!(desk_restart("/a/X.app/run", true).unwrap().args, ["-n", "/a/X.app"]);
        assert!(desk_restart(".app/a", true).is_none());
        assert_eq!(desk_restart("/bin/a", false).unwrap().program, "/bin/a");
        assert_eq!(desk_voice_step(Some(2), 2, 0), DeskVoiceStep::Resume);
        assert_eq!(desk_voice_step(Some(3), 2, 0), DeskVoiceStep::Absent);
        assert_eq!(desk_voice_step(None, 2, 1), DeskVoiceStep::Open);
        assert!(!desk_voice_progress(119_999));
        assert!(desk_voice_progress(120_000));
        assert!(desk_mini_supported("windows", false, true, true));
        assert!(!desk_mini_supported("linux", false, true, true));
        assert_eq!(desk_mini_step(true, true, true, true, None), DeskMiniStep::Stay);
        assert_eq!(desk_mini_step(false, false, true, true, None), DeskMiniStep::Ask);
        assert_eq!(desk_mini_step(false, true, true, false, Some(true)), DeskMiniStep::Restore);
        assert_eq!(desk_mini_step(false, true, true, true, Some(true)), DeskMiniStep::Entered);
    }
}
