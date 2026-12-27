//! Decisions made between host file operations. The host owns the exclusive file,
//! the open descriptor and the platform process handles. Never accept an unknown ACL.
use crate::{calls, names, wire};
use std::collections::HashSet;

names! {
    pub enum PrivateAccessModel { Posix, WindowsAcl, IosSandbox }
    pub enum PrivateVaultOp { Keep, Retire, Forget }
    pub enum PrivateVaultStep { Local, Verify, InspectFolder, Marker, Scrub, DeleteVault }
    pub enum PrivateFileOp {
        Owner, CheckParent, CreateParent, CheckDirectory, SecureDirectory, SecureDirectoryAcl,
        CheckTarget, CreateTemp, CheckFile, Chmod, CheckMode, SecureAcl, CheckAcl,
        WriteEmpty, Replace
    }
    pub enum PrivateTempAction { Create, Refuse, Next, Probe, Fail }
    pub enum PrivateAclPhase { Probe, Grant, Query, Remove, Recheck, Verify, Done }
}

wire! {
    pub struct PrivateCommand {
        pub label:String,
        pub args:Vec<String>,
    }
    pub struct PrivateOwner {
        pub account:String,
        pub sid:String,
    }
    pub struct PrivateAclReply {
        pub phase:PrivateAclPhase,
        pub exit:i64,
        pub output:String,
        pub error:String,
    }
    pub struct PrivateAclStep {
        pub phase:PrivateAclPhase,
        pub args:Vec<String>,
        pub command:String,
        pub problem:Option<String>,
    }
}

impl PrivateOwner {
    fn owns(&self, principal: &str) -> bool {
        let value = principal.trim().to_lowercase();
        value == self.account.to_lowercase() || value == self.sid.to_lowercase() || value == format!("*{}", self.sid.to_lowercase())
    }
}

fn directory_name(path: &str) -> &str {
    let mut text = path;
    while text.len() > 1 && text.ends_with(['/', '\\']) {
        if text.len() == 3 && text.as_bytes()[1] == b':' {
            break;
        }
        text = &text[..text.len() - 1];
    }
    text
}

// icacls can echo non-ASCII characters through the console code page. Match the
// prefix in UTF-16 units, including the spacing between the name and the first ACE.
fn first_entry<'a>(line: &'a str, path: &str) -> Option<&'a str> {
    for candidate in [path, directory_name(path)] {
        let count = candidate.encode_utf16().count();
        let mut units = 0;
        let Some((end, _)) = line.char_indices().find(|&(_, ch)| {
            if units == count {
                return true;
            }
            units += ch.len_utf16();
            false
        }) else {
            continue;
        };
        let (prefix, rest) = line.split_at(end);
        if !rest.starts_with([' ', '\t']) {
            continue;
        }
        let norm = |s: &str| s.replace('/', "\\").to_lowercase();
        let echo = norm(prefix);
        let path = norm(candidate);
        if echo.encode_utf16().count() == path.encode_utf16().count()
            && echo.encode_utf16().zip(path.encode_utf16()).all(|(a, b)| a == b || a > 127 || b > 127)
        {
            return Some(rest.trim());
        }
    }
    None
}

struct Entry<'a> {
    principal: &'a str,
    flags: HashSet<String>,
}

fn parse<'a>(output: &'a str, path: &str) -> Option<Vec<Entry<'a>>> {
    let mut lines = output.lines().skip_while(|line| line.trim().is_empty());
    let first = first_entry(lines.next()?, path)?;
    let entries = std::iter::once(first).chain(lines.map(str::trim).take_while(|s| !s.is_empty()));
    entries
        .map(|entry| {
            let (principal, mut flags) = entry.rsplit_once(':')?;
            let principal = principal.trim();
            if principal.is_empty() {
                return None;
            }
            let mut tokens = HashSet::new();
            while !flags.is_empty() {
                let (group, rest) = flags.strip_prefix('(')?.split_once(')')?;
                if group.is_empty() || !group.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b',' | b'_')) {
                    return None;
                }
                tokens.extend(group.split(',').filter(|it| !it.is_empty()).map(str::to_ascii_uppercase));
                flags = rest;
            }
            if tokens.is_empty() {
                return None;
            }
            Some(Entry { principal, flags: tokens })
        })
        .collect()
}

fn validate(entries: &[Entry<'_>], owner: &PrivateOwner, folder: bool) -> Option<String> {
    if entries.is_empty() {
        return Some("ACL output could not be parsed or contained no ACEs".into());
    }
    let (mut direct, mut files, mut folders) = (false, false, false);
    for entry in entries {
        let principal = entry.principal;
        let flags = &entry.flags;
        if flags.contains("I") {
            return Some(format!("inherited ACE present for {principal}"));
        }
        if flags.contains("DENY") || flags.contains("N") {
            return Some(format!("deny or no-access ACE present for {principal}"));
        }
        if !owner.owns(principal) {
            return Some(format!("unauthorized principal {principal}"));
        }
        if flags.contains("F") {
            direct |= !flags.contains("IO");
            files |= flags.contains("OI");
            folders |= flags.contains("CI");
        }
    }
    if !direct {
        return Some("owner full-control ACE missing".into());
    }
    if folder && !(files && folders) {
        return Some("directory owner ACE missing (OI)(CI) inheritance flags".into());
    }
    None
}

fn acl(path: &str, owner: &PrivateOwner, folder: bool, enforce: bool, reply: Option<PrivateAclReply>) -> Result<PrivateAclStep, String> {
    use PrivateAclPhase::*;
    let step = |phase, command: &str, args| Ok(PrivateAclStep { phase, command: command.into(), args, problem: None });
    let done = || step(Done, "", vec![]);
    let query = |phase| step(phase, "icacls", vec![path.to_owned()]);
    let grant = || {
        let rights = if folder { "(OI)(CI)(F)" } else { "(F)" };
        step(Grant, "icacls /grant:r", vec![path.to_owned(), "/inheritance:r".into(), "/grant:r".into(), format!("*{}:{rights}", owner.sid)])
    };
    let Some(answer) = reply else {
        return if !enforce {
            query(Verify)
        } else if folder {
            query(Probe)
        } else {
            grant()
        };
    };
    if answer.exit != 0 {
        let operation = match answer.phase {
            Probe => return grant(),
            Grant => "icacls ACL enforcement",
            Query => "icacls ACL query",
            Remove => "icacls /remove",
            Recheck => "icacls ACL verification query",
            Verify => "icacls ACL verification",
            Done => return Err("Unexpected icacls response".into()),
        };
        let err = answer.error.trim();
        let why = if err.is_empty() { String::new() } else { format!(": {err}") };
        return Err(format!("{operation} failed with exit code {}{why}", answer.exit));
    }
    match answer.phase {
        Grant => return query(Query),
        Remove => return query(Recheck),
        Done => return Err("Unexpected icacls response".into()),
        _ => {}
    }
    let entries = parse(&answer.output, path).unwrap_or_default();
    if answer.phase == Query {
        let mut seen = HashSet::new();
        let mut args = vec![path.to_owned()];
        for entry in &entries {
            let p = entry.principal;
            if !owner.owns(p) && seen.insert(p.to_lowercase()) {
                args.push("/remove".into());
                args.push(if p.starts_with("S-") { format!("*{p}") } else { p.to_owned() });
            }
        }
        if args.len() > 1 {
            return step(Remove, "icacls /remove", args);
        }
    }
    if let Some(problem) = validate(&entries, owner, folder) {
        if answer.phase == Probe {
            return grant();
        }
        return Err(format!("Windows ACL verification failed: {problem}"));
    }
    done()
}

calls! {
    now {
        /// The legacy Windows override explicitly chooses POSIX when false,
        /// even if the host normally uses a sandbox.
        pub fn private_access(system:&str,windows:Option<bool>) -> PrivateAccessModel {
            use PrivateAccessModel::*;
            match windows {
                Some(true)=>WindowsAcl,
                Some(false)=>Posix,
                None=>match system {"windows"=>WindowsAcl,"ios"=>IosSandbox,_=>Posix},
            }
        }
        /// A folder may already be closed. A newly created temporary file is
        /// always restricted before use, regardless of its initial mode.
        pub fn private_chmod(path:&str,directory:bool,prior:Option<i64>) -> Option<PrivateCommand> {
            if directory && prior.is_some_and(|mode|private_mode(mode,true).is_none()) {return None}
            let mode=if directory {"700"} else {"600"};
            Some(PrivateCommand{label:format!("chmod {mode}"),args:vec![mode.into(),private_chmod_arg(path)]})
        }
        pub fn private_owner_command() -> PrivateCommand {
            PrivateCommand{label:"whoami /user".into(),args:["/user","/fo","csv","/nh"].map(String::from).to_vec()}
        }
        /// Never inspect or retire a legacy secret until the new vault copy
        /// has been verified. A valid marker ends the plan at InspectFolder.
        pub fn private_vault_plan(op:PrivateVaultOp,vault:bool,system:&str,markers:Option<bool>) -> Vec<PrivateVaultStep> {
            use PrivateVaultOp::*;
            use PrivateVaultStep::*;
            let markers=markers.unwrap_or(matches!(system,"windows"|"linux"));
            match op {
                Keep if !vault => vec![Local],
                Keep if markers => vec![Verify,InspectFolder,Marker],
                Keep => vec![Verify,Scrub],
                Retire if markers => vec![Marker],
                Retire => vec![Scrub],
                Forget if vault => vec![DeleteVault,Scrub],
                Forget => vec![Scrub],
            }
        }

        /// One write order for both synchronous and asynchronous hosts. Following Replace the
        /// file operations refer to the destination. Temp cleanup belongs only to its creator.
        pub fn private_operations(windows:bool, sandbox:bool, write:bool, secure_parent:bool) -> Vec<PrivateFileOp> {
            use PrivateFileOp::*;
            let mut ops = vec![];
            if windows { ops.push(Owner) }
            ops.extend([CheckParent, CreateParent, CheckDirectory]);
            if secure_parent && !sandbox {
                if windows { ops.extend([SecureDirectoryAcl, CheckDirectory]); }
                else { ops.push(SecureDirectory); }
            }
            if !write { return ops }
            ops.extend([CheckTarget, CreateTemp, CheckFile]);
            if windows { ops.extend([SecureAcl, CheckFile]); }
            else if !sandbox { ops.extend([Chmod, CheckFile, CheckMode]); }
            ops.extend([CheckFile, WriteEmpty]);
            for after_rename in [false,true] {
                if after_rename { ops.extend([CheckTarget, Replace]) }
                ops.push(CheckFile);
                if windows { ops.push(CheckAcl) }
                else if !sandbox { ops.push(CheckMode) }
            }
            ops
        }
        pub fn private_type(actual:&str, expected:&str, allow_missing:bool, symlink:bool, missing:bool, directory:bool) -> Option<String> {
            if symlink {
                return Some(if !allow_missing { format!("Refusing symlink (expected {expected})") }
                    else if directory { "Refusing symlink directory".into() }
                    else { "Refusing to overwrite symlink".into() })
            }
            if expected == actual || (allow_missing && missing) { return None }
            if allow_missing && !directory { return Some(format!("Target is not a regular file ({actual})")) }
            Some(format!("Expected {expected} but found {actual}"))
        }
        pub fn private_mode(actual:i64, directory:bool) -> Option<String> {
            let expected=if directory {0o700} else {0o600};
            let actual=actual & 0o777;
            (actual != expected).then(||format!("Permissions verification failed: got {actual:04o}, expected {expected:04o}"))
        }
        pub fn private_owner(output:&str) -> Option<PrivateOwner> {
            output.lines().find_map(|raw| {
                let line=raw.replacen('\u{feff}',"",1);
                let (account,sid)=line.trim().strip_prefix('"')?.strip_suffix('"')?.split_once("\",\"")?;
                let account=account.trim();
                let parts=sid.strip_prefix("S-")?;
                if account.is_empty() || account.contains('"') || !parts.contains('-') ||
                    !parts.split('-').all(|v|!v.is_empty() && v.bytes().all(|b|b.is_ascii_digit())) {return None}
                Some(PrivateOwner{account:account.into(),sid:sid.into()})
            })
        }
        pub fn private_acl(path:&str, owner:PrivateOwner, folder:bool, enforce:bool, reply:Option<PrivateAclReply>) -> PrivateAclStep {
            acl(path,&owner,folder,enforce,reply).unwrap_or_else(|problem|PrivateAclStep{
                phase:PrivateAclPhase::Done,command:String::new(),args:vec![],problem:Some(problem)
            })
        }
        pub fn private_path(path:&str) -> String {
            directory_name(path).into()
        }
        pub fn private_chmod_arg(path:&str) -> String {
            if path.starts_with('-') {format!("./{path}")} else {path.to_owned()}
        }
        pub fn private_temp(path:&str, process:i64, sequence:i64, attempt:u32) -> Option<String> {
            if attempt >= 16 {return None}
            let suffix=crate::files::hex(&crate::crypto::random::<8>());
            Some(format!("{path}.{process}.{sequence}.{suffix}.tmp"))
        }
        // A caller-selected path must never be retried or silently substituted.
        // An unclassified create failure gets a second no-follow probe for a race.
        pub fn private_candidate(fixed:bool,present:bool) -> PrivateTempAction {
            use PrivateTempAction::*;
            if !present {Create} else if fixed {Refuse} else {Next}
        }
        pub fn private_retry(fixed:bool, collision:bool, present:Option<bool>) -> PrivateTempAction {
            use PrivateTempAction::*;
            if fixed {return Fail}
            match (collision, present) {
                (true,_) | (_,Some(true)) => Next,
                (_,None) => Probe,
                (_,Some(false)) => Fail,
            }
        }
        pub fn private_command_issue(command:&str,exit:i64,error:&str) -> Option<String> {
            if exit==0 {return None}
            let err=crate::text::units::trim(error);
            let why=if err.is_empty() {String::new()} else {format!(": {err}")};
            Some(format!("{command} failed with exit code {exit}{why}"))
        }
        pub fn private_system_exe(name:&str,root:Option<&str>,windir:Option<&str>) -> Option<String> {
            let dir=root.or(windir).filter(|v|!v.is_empty())?;
            let sep=if dir.ends_with(['\\','/']) {""} else {"\\"};
            Some(format!("{dir}{sep}System32\\{name}.exe"))
        }
        pub fn private_collision(exists:bool, code:Option<i64>) -> bool {
            exists || matches!(code,Some(17|80|183))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use PrivateAclPhase::*;

    #[test]
    fn writer_matches_host_recording() {
        let mut answers = Vec::new();
        for fixed in [false, true] {
            for present in [false, true] {
                answers.push(format!("{:?}", private_candidate(fixed, present)));
            }
            for collision in [false, true] {
                for present in [None, Some(false), Some(true)] {
                    answers.push(format!("{:?}", private_retry(fixed, collision, present)));
                }
            }
        }
        for exit in [0, 1, -1] {
            for msg in ["", " \u{feff} denied \n"] {
                answers.push(private_command_issue("cmd", exit, msg).unwrap_or_else(|| "-".into()));
            }
        }
        for root in [None, Some(""), Some(r"C:\Windows"), Some("D:\\Sys/"), Some("E:\\")] {
            answers.push(private_system_exe("whoami", root, Some("B:")).unwrap_or_else(|| "-".into()));
        }
        assert_eq!(answers, include_str!("private_writer.txt").lines().collect::<Vec<_>>());
    }

    fn owner() -> PrivateOwner {
        private_owner("\u{feff}\"TEST\\Alice\",\"S-1-5-21-1001\"\r\n").unwrap()
    }
    fn step(phase: PrivateAclPhase, output: &str) -> PrivateAclStep {
        private_acl(r"C:\private\", owner(), true, true, Some(PrivateAclReply { phase, exit: 0, output: output.into(), error: String::new() }))
    }

    #[test]
    fn no_plaintext_before_permissions_and_recheck_after_rename() {
        use PrivateFileOp::*;
        for (windows, sandbox) in [(true, false), (false, false), (false, true)] {
            let ops = private_operations(windows, sandbox, true, true);
            let at = |op| ops.iter().position(|i| *i == op).unwrap();
            assert!(at(CheckParent) < at(CreateParent) && at(CheckTarget) < at(CreateTemp));
            assert!(at(CreateTemp) < at(CheckFile) && at(CheckFile) < at(WriteEmpty) && at(WriteEmpty) < at(Replace));
            assert_eq!(ops.iter().filter(|op| **op == CheckTarget).count(), 2);
            if windows {
                assert!(at(SecureAcl) < at(WriteEmpty) && at(CheckAcl) < at(Replace));
                assert_eq!(ops.last(), Some(&CheckAcl));
            } else if sandbox {
                assert!(!ops.contains(&Chmod) && !ops.contains(&SecureAcl));
                assert_eq!(ops.last(), Some(&CheckFile));
            } else {
                assert!(at(Chmod) < at(CheckMode) && at(CheckMode) < at(WriteEmpty));
                assert_eq!(ops.last(), Some(&CheckMode));
            }
        }
        assert_eq!(private_mode(0o100600, false), None);
        assert!(private_mode(0o644, false).is_some());
        assert!(private_type("link", "directory", true, true, false, true).is_some());
    }

    #[test]
    fn windows_owner_only() {
        let valid = "C:\\private TEST\\ALICE:(OI)(CI)(F)\r\n\r\nSuccessfully processed 1 files";
        assert_eq!(step(Probe, valid).phase, Done);
        assert!(step(Verify, valid).problem.is_none());
        assert_eq!(step(Probe, "unreadable").phase, Grant);
        assert_eq!(step(Grant, "").phase, Query);
        let leftovers = "C:\\private *S-1-5-21-1001:(OI)(CI)(F)\n   Others:(R)\n   OTHERS:(R)\n   S-1-3:(F)";
        let remove = step(Query, leftovers);
        assert_eq!(remove.phase, Remove);
        assert_eq!(remove.args, [r"C:\private\", "/remove", "Others", "/remove", "*S-1-3"]);
        assert_eq!(step(Remove, "").phase, Recheck);
        assert!(step(Recheck, leftovers).problem.is_some());
        for flags in ["(I)(F)", "(DENY)(F)", "(N)(F)", "(OI)(CI)(IO)(F)", "(F)", "(OI)(CI)(R)", "(F)xyz"] {
            assert!(step(Verify, &format!("C:\\private TEST\\Alice:{flags}")).problem.is_some())
        }
        assert!(private_owner("\"\",\"S-1-4\"").is_none());
        assert!(private_owner("\"Alice\",\"S-1-X\"").is_none());
    }

    #[test]
    fn paths_and_collisions() {
        assert_eq!(private_path(r"C:\\\"), r"C:\");
        assert_eq!(private_path("///"), "/");
        assert_eq!(private_path("/folder/"), "/folder");
        assert_eq!(private_chmod_arg("-x"), "./-x");
        assert!(private_temp("key", 100, 2, 15).unwrap().ends_with(".tmp"));
        assert_eq!(private_temp("key", 100, 2, 16), None);
        for code in [17, 80, 183] {
            assert!(private_collision(false, Some(code)))
        }
        assert!(!private_collision(false, Some(5)));
    }
}

#[cfg(test)]
mod permissions {
    use super::*;
    #[test]
    fn command_arguments_marker_paths_and_overrides_match_the_device() {
        let mut rows = include_str!("../vectors/desktop_permissions_v1.txt").lines();
        for system in ["macos", "ios", "windows", "linux"] {
            for windows in [None, Some(false), Some(true)] {
                assert_eq!(format!("{:?}", private_access(system, windows)), rows.next().unwrap());
            }
        }
        for directory in [false, true] {
            for prior in [None, Some(0o700), Some(0o600), Some(0o40700), Some(0o644)] {
                for path in ["-x", "key"] {
                    let command = private_chmod(path, directory, prior);
                    let got = command.map_or_else(|| "-".into(), |v| format!("{} {}", v.label, v.args.join(" ")));
                    assert_eq!(got, rows.next().unwrap());
                }
            }
        }
        use PrivateVaultOp::*;
        use PrivateVaultStep::*;
        for vault in [false, true] {
            for marked in [false, true] {
                for left in [false, true] {
                    for op in [Keep, Retire, Forget] {
                        let mut seen = vec![];
                        for step in private_vault_plan(op, vault, "macos", Some(marked)) {
                            if step == InspectFolder && !left {
                                continue;
                            }
                            seen.push(format!("{step:?}"));
                            if step == InspectFolder {
                                break;
                            }
                        }
                        assert_eq!(seen.join(","), rows.next().unwrap());
                    }
                }
            }
        }
        assert_eq!(private_vault_plan(Keep, true, "linux", None), [Verify, InspectFolder, Marker]);
        assert_eq!(private_vault_plan(Keep, true, "windows", None), [Verify, InspectFolder, Marker]);
        assert_eq!(private_vault_plan(Keep, true, "ios", None), [Verify, Scrub]);
        let command = private_owner_command();
        assert_eq!(format!("{}|{}", command.label, command.args.join(",")), rows.next().unwrap());
        assert!(rows.next().is_none());
    }
}
