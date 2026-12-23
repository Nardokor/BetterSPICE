//! An update of a copy this account may not write to (an all-users install under Program Files): which way a patch goes
//! in, and the one step that runs as administrator.
//!
//! The app keeps running without rights. It starts the exe of the install itself as administrator, once, as
//! `betterspice.exe --apply-patch <file> --from <version> --answer <id>` (Windows asks the person), waits for it and reads
//! its answer. `--recover-patch --answer <id>` puts back an update that was cut off. No window, no settings, no network,
//! no log in that step.
//!
//! Threats: another program of the same person, without rights, wants the administrator step to do its work. Everything
//! that account can write is therefore hostile: the settings folder, the downloaded patch, the environment, the arguments.
//!   T1  Another program is started in place of ours. Only an exe under the real Program Files that this account can't
//!       write is ever elevated ([`plan`]); the folder comes from Windows, not from the environment.
//!   T2  A changed or foreign patch. The step checks the signature itself with the key compiled into it. The app's own
//!       check before counts for nothing there.
//!   T3  The patch is swapped between the check and the use. The step first makes its own copy inside the install, where
//!       only administrators write ([`take_in`]), and checks and unpacks that copy.
//!   T4  Arguments that point elsewhere. The install is the folder of the running exe and the installed version is the one
//!       compiled into it; `--from` is not believed. `<file>` is only read, a plain file on a drive, at most [`MAX_PATCH`]
//!       bytes. `<id>` is 16 hex digits, or the step ends.
//!   T5  An older, signed patch to bring an old fault back. Refused by the version check (patch.rs).
//!   T6  A link planted where the step writes. It writes only below the install folder, the answer too; nothing in the
//!       settings folder, no temporary folder. In the registry only the entry of this copy in HKLM, never one in HKCU
//!       ([`crate::installed`]).
//!   T7  The environment. The test variables of patch.rs are removed at the start of the step, and a release build reads
//!       no key from the environment.
//!   T8  A library planted beside the exe or in the working folder. The exe's folder is the protected install, and the
//!       working folder is the same.
//! Left: Windows shows the question for an unsigned program (publisher unknown), so another program can ask for itself
//! with a look-alike. Only a code signature ends that.
use crate::installed::{self, Entries};
use crate::patch::{self, Applied, PatchError};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf, Prefix};

/// The largest patch file the administrator step copies (the 1.2.0 Windows patch is well under 100 MB).
pub const MAX_PATCH: u64 = 1 << 30;
const ANSWER: &str = "answer.json";
/// Windows' "the person said no" (ERROR_CANCELLED).
const REFUSED: u32 = 1223;

/// How an update gets into the install.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Plan {
    /// This account can write there: no question.
    Direct,
    /// Windows is asked for administrator rights for the patch step.
    Elevate,
    /// Not writable, and not a place whose exe may be run as administrator.
    Refuse(String),
}

/// The way into the install of `exe`, whose folder is `root`.
pub fn plan(root: &Path, exe: &Path) -> Plan {
    let programs = if cfg!(windows) { program_files() } else { vec![] };
    decide(is_writable(root), can_change(exe), is_below_any(root, &programs))
}

fn decide(folder_writable: bool, exe_writable: bool, in_program_files: bool) -> Plan {
    match (folder_writable, exe_writable, in_program_files) {
        (true, _, _) => Plan::Direct,
        (false, false, true) => Plan::Elevate,
        _ => Plan::Refuse("this copy is in a folder you cannot change. Run the setup to update it".into()),
    }
}

/// Can this account make files in the install folder? Tried, not guessed: rights come from many places.
pub fn is_writable(root: &Path) -> bool {
    let work = patch::work_dir(root);
    let probe = work.with_extension("probe");
    let ok = fs::write(&probe, b"").is_ok();
    let _ = fs::remove_file(&probe);
    ok
}

/// May this account change the file? Windows checks the rights before it says that a running exe is in use, so only
/// "access denied" means no.
fn can_change(file: &Path) -> bool {
    match fs::OpenOptions::new().write(true).open(file) {
        Ok(_) => true,
        Err(e) => e.kind() != std::io::ErrorKind::PermissionDenied,
    }
}

/// Is `dir` really (links resolved) a folder below one of `parents`?
fn is_below_any(dir: &Path, parents: &[PathBuf]) -> bool {
    let low = |p: &Path| fs::canonicalize(p).ok().map(|c| PathBuf::from(c.to_string_lossy().to_lowercase()));
    let Some(d) = low(dir) else { return false };
    parents.iter().filter_map(|p| low(p)).any(|p| d != p && d.starts_with(&p))
}

/// Eight random bytes as hex: ties an answer to the step it was asked of.
pub fn new_id() -> Result<String, PatchError> {
    let mut b = [0u8; 8];
    getrandom::getrandom(&mut b).map_err(|e| format!("no random numbers from the system: {e}"))?;
    Ok(crate::sign::hex(&b))
}

fn is_id(s: &str) -> bool {
    s.len() == 16 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[derive(Serialize, Deserialize, Debug)]
struct Answer {
    id: String,
    #[serde(default)]
    applied: Option<Applied>,
    #[serde(default)]
    recovered: Option<patch::Recovered>,
    #[serde(default)]
    error: Option<String>,
}

/* ---------- the administrator's side ---------- */

/// What the command line of the step says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Apply { file: PathBuf, id: String },
    Recover { id: String },
}

/// `<exe> --apply-patch <file> [--from <version>] --answer <id>` or `<exe> --recover-patch --answer <id>`. None: not a call
/// of the administrator step (the Linux one has no `--answer`), or a bad one.
pub fn parse_step(args: &[String]) -> Option<Step> {
    let at = args.iter().position(|a| a == "--answer")?;
    let id = args.get(at + 1).filter(|s| is_id(s))?.clone();
    match args.get(1).map(String::as_str) {
        Some("--apply-patch") if at > 2 => Some(Step::Apply { file: PathBuf::from(args.get(2)?), id }),
        Some("--recover-patch") => Some(Step::Recover { id }),
        _ => None,
    }
}

/// Run the step on the install at `root` and leave the answer in its working folder. 0 when it took.
pub fn run_step(step: &Step, root: &Path, platform: &str, installed: &str, public_key: &str) -> i32 {
    run_step_in(step, root, platform, installed, public_key, &Entries::everyone())
}

pub(crate) fn run_step_in(step: &Step, root: &Path, platform: &str, installed: &str, public_key: &str, entries: &Entries) -> i32 {
    // T7
    for v in ["BS_PATCH_TEST_FAIL_AT", "BS_PATCH_TEST_EXIT_AT"] {
        std::env::remove_var(v);
    }
    let answer = match step {
        Step::Apply { file, id } => {
            let r = take_in(file, root, id, public_key).and_then(|own| {
                let r = installed::apply(&own, root, platform, installed, public_key, entries, |_, _| {});
                let _ = fs::remove_file(&own);
                r
            });
            match r {
                Ok(a) => Answer { id: id.clone(), applied: Some(a), recovered: None, error: None },
                Err(e) => Answer { id: id.clone(), applied: None, recovered: None, error: Some(e.to_string()) },
            }
        }
        Step::Recover { id } => Answer { id: id.clone(), applied: None, recovered: Some(installed::recover(root, installed, entries)), error: None },
    };
    let ok = answer.error.is_none();
    match write_answer(root, &answer) {
        Ok(()) if ok => 0,
        _ => 1,
    }
}

fn write_answer(root: &Path, a: &Answer) -> std::io::Result<()> {
    let work = patch::work_dir(root);
    fs::create_dir_all(&work)?;
    let tmp = work.join("answer.tmp");
    fs::write(&tmp, serde_json::to_vec(a).map_err(std::io::Error::other)?)?;
    fs::rename(&tmp, work.join(ANSWER))
}

/// T3, T4: the step's own copy of the patch, in the install's working folder. The signature is read first, so that a file
/// that is no patch is never copied; the copy is checked again when it is applied.
fn take_in(file: &Path, root: &Path, id: &str, public_key: &str) -> Result<PathBuf, PatchError> {
    let drive = matches!(file.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)));
    if (cfg!(windows) && !drive) || !file.is_absolute() {
        return Err("the patch must be a file on a drive of this PC. Nothing was changed".into());
    }
    let meta = fs::metadata(file).map_err(|e| format!("{}: {e}", file.display()))?;
    if !meta.is_file() || meta.len() > MAX_PATCH {
        return Err(format!("{} is not a BetterSPICE patch. Nothing was changed", file.display()).into());
    }
    patch::read(file, public_key)?;
    let work = patch::work_dir(root);
    fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
    // a copy an earlier step could not delete
    for e in fs::read_dir(&work).map_err(|e| format!("{}: {e}", work.display()))?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with("in-") && name.ends_with(".patch") {
            let _ = fs::remove_file(e.path());
        }
    }
    let own = work.join(format!("in-{id}.patch"));
    let copy = || -> std::io::Result<u64> {
        let mut from = fs::File::open(file)?.take(MAX_PATCH);
        let mut to = fs::OpenOptions::new().write(true).create_new(true).open(&own)?;
        let n = std::io::copy(&mut from, &mut to)?;
        to.flush()?;
        to.sync_all()?;
        Ok(n)
    };
    copy().map_err(|e| {
        let _ = fs::remove_file(&own);
        format!("the patch could not be copied into {}: {e}. Nothing was changed", work.display())
    })?;
    Ok(own)
}

/* ---------- the app's side ---------- */

/// Why the step did not start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotStarted {
    Refused,
    Failed(String),
}

/// Apply `file` as administrator: start the step through `start` (the exe, its command line, its working folder; returns
/// the exit code), then read its answer.
pub fn apply(file: &Path, from: &str, root: &Path, exe: &Path, start: impl Fn(&Path, &str, &Path) -> Result<u32, NotStarted>) -> Result<Applied, PatchError> {
    let id = new_id()?;
    let line = format!("--apply-patch {} --from {} --answer {id}", quote(&file.to_string_lossy())?, quote(from)?);
    let a = ask(&line, &id, root, exe, start)?;
    match (a.applied, a.error) {
        (Some(a), None) => Ok(a),
        (_, Some(e)) => Err(e.into()),
        _ => Err("the update step gave no answer".into()),
    }
}

/// Put back an update that was cut off, as administrator.
pub fn recover(root: &Path, exe: &Path, start: impl Fn(&Path, &str, &Path) -> Result<u32, NotStarted>) -> Result<patch::Recovered, PatchError> {
    let id = new_id()?;
    let a = ask(&format!("--recover-patch --answer {id}"), &id, root, exe, start)?;
    a.recovered.ok_or_else(|| a.error.map_or_else(|| "the update step gave no answer".into(), PatchError::from))
}

fn ask(line: &str, id: &str, root: &Path, exe: &Path, start: impl Fn(&Path, &str, &Path) -> Result<u32, NotStarted>) -> Result<Answer, PatchError> {
    let code = start(exe, line, root).map_err(|e| match e {
        NotStarted::Refused => "Windows was not given permission. Nothing was changed".to_string(),
        NotStarted::Failed(e) => format!("the update step did not start: {e}. Nothing was changed"),
    })?;
    fs::read(patch::work_dir(root).join(ANSWER))
        .ok()
        .and_then(|b| serde_json::from_slice::<Answer>(&b).ok())
        .filter(|a| a.id == id)
        .ok_or_else(|| format!("the update step ended without an answer (code {code}). Start BetterSPICE again to check the update").into())
}

/// One argument as Windows programs read it back (CommandLineToArgvW and the C runtime).
fn quote(arg: &str) -> Result<String, PatchError> {
    if arg.contains(['"', '\0', '\r', '\n']) {
        return Err("this file name cannot be passed on. Rename the file".into());
    }
    let tail = arg.len() - arg.trim_end_matches('\\').len();
    Ok(format!("\"{arg}{}\"", "\\".repeat(tail)))
}

/// The Program Files folders of this PC, from Windows itself.
#[cfg(windows)]
fn program_files() -> Vec<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    #[repr(C)]
    struct Guid(u32, u16, u16, [u8; 8]);
    #[link(name = "shell32")]
    extern "system" {
        fn SHGetKnownFolderPath(id: *const Guid, flags: u32, token: isize, path: *mut *mut u16) -> i32;
    }
    #[link(name = "ole32")]
    extern "system" {
        fn CoTaskMemFree(p: *mut u16);
    }
    // FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86
    let ids = [
        Guid(0x905e_63b6, 0xc1bf, 0x494e, [0xb2, 0x9c, 0x65, 0xb7, 0x32, 0xd3, 0xd2, 0x1a]),
        Guid(0x7c5a_40ef, 0xa0fb, 0x4bfc, [0x87, 0x4a, 0xc0, 0xf2, 0xe0, 0xb9, 0xfa, 0x8e]),
    ];
    let mut out = vec![];
    for id in &ids {
        let mut p: *mut u16 = std::ptr::null_mut();
        // SAFETY: a valid id and out pointer; on success p is a zero-terminated string that is copied, then freed as documented
        unsafe {
            if SHGetKnownFolderPath(id, 0, 0, &mut p) == 0 && !p.is_null() {
                let n = (0..).take_while(|&i| *p.add(i) != 0).count();
                out.push(PathBuf::from(std::ffi::OsString::from_wide(std::slice::from_raw_parts(p, n))));
            }
            CoTaskMemFree(p);
        }
    }
    out
}
#[cfg(not(windows))]
fn program_files() -> Vec<PathBuf> {
    vec![]
}

/// Start `exe` as administrator (Windows asks the person), hidden, and wait for it.
#[cfg(windows)]
pub fn start_as_admin(exe: &Path, line: &str, folder: &Path) -> Result<u32, NotStarted> {
    start_with("runas", exe, line, folder)
}
#[cfg(not(windows))]
pub fn start_as_admin(_exe: &Path, _line: &str, _folder: &Path) -> Result<u32, NotStarted> {
    Err(NotStarted::Failed("only on Windows".into()))
}

/// `verb`: "runas", or "open" in the tests, which starts the same way without asking for rights.
#[cfg(windows)]
fn start_with(verb: &str, exe: &Path, line: &str, folder: &Path) -> Result<u32, NotStarted> {
    use std::os::windows::ffi::OsStrExt;
    #[repr(C)]
    struct Info {
        size: u32,
        mask: u32,
        hwnd: isize,
        verb: *const u16,
        file: *const u16,
        parameters: *const u16,
        directory: *const u16,
        show: i32,
        instance: isize,
        id_list: *const u8,
        class: *const u16,
        class_key: isize,
        hot_key: u32,
        icon: isize,
        process: isize,
    }
    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteExW(i: *mut Info) -> i32;
    }
    #[link(name = "ole32")]
    extern "system" {
        fn CoInitializeEx(reserved: *const u8, model: u32) -> i32;
        fn CoUninitialize();
    }
    #[link(name = "user32")]
    extern "system" {
        fn GetForegroundWindow() -> isize;
        fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn WaitForSingleObject(h: isize, ms: u32) -> u32;
        fn GetExitCodeProcess(h: isize, code: *mut u32) -> i32;
        fn CloseHandle(h: isize) -> i32;
    }
    const NO_CLOSE_PROCESS: u32 = 0x40;
    const NO_ASYNC: u32 = 0x100;
    const NO_UI: u32 = 0x400;
    // without the \\?\ of a resolved path: the shell does not take it
    let plain = |p: &Path| p.to_string_lossy().trim_start_matches(r"\\?\").to_string();
    let wide = |s: &str| std::ffi::OsStr::new(s).encode_wide().chain(Some(0)).collect::<Vec<u16>>();
    let (verb, file, parameters, directory) = (wide(verb), wide(&plain(exe)), wide(line), wide(&plain(folder)));
    // SAFETY: plain Win32 calls; the strings and the struct live through them, the process handle is checked and closed here,
    // and COM is left only when this call entered it
    unsafe {
        let com = CoInitializeEx(std::ptr::null(), 2) >= 0; // apartment threaded, as ShellExecuteEx asks for
        // our own window owns Windows' question, so that it opens in front instead of blinking in the taskbar
        let mut hwnd = GetForegroundWindow();
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid != std::process::id() {
            hwnd = 0;
        }
        let mut i = Info {
            size: std::mem::size_of::<Info>() as u32,
            mask: NO_CLOSE_PROCESS | NO_ASYNC | NO_UI,
            hwnd,
            verb: verb.as_ptr(),
            file: file.as_ptr(),
            parameters: parameters.as_ptr(),
            directory: directory.as_ptr(),
            show: 0,
            instance: 0,
            id_list: std::ptr::null(),
            class: std::ptr::null(),
            class_key: 0,
            hot_key: 0,
            icon: 0,
            process: 0,
        };
        let started = ShellExecuteExW(&mut i) != 0;
        let error = std::io::Error::last_os_error();
        let result = if !started {
            Err(if error.raw_os_error() == Some(REFUSED as i32) { NotStarted::Refused } else { NotStarted::Failed(error.to_string()) })
        } else if i.process == 0 {
            Err(NotStarted::Failed("Windows gave no process".into()))
        } else {
            let mut code = u32::MAX;
            WaitForSingleObject(i.process, u32::MAX);
            GetExitCodeProcess(i.process, &mut code);
            CloseHandle(i.process);
            Ok(code)
        };
        if com {
            CoUninitialize();
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sign;

    struct Tmp(PathBuf);
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    impl Tmp {
        fn new(tag: &str) -> Tmp {
            let d = std::env::temp_dir().join(format!("bs-elevate-{tag}-{}", new_id().unwrap()));
            fs::create_dir_all(&d).unwrap();
            Tmp(d)
        }
    }

    /// An install at 1.2.0 in a folder with a space, and a signed patch to 1.3.0 beside it.
    struct Fixture {
        t: Tmp,
        root: PathBuf,
        patch: PathBuf,
        public: String,
    }
    fn fixture(tag: &str, version: &str) -> Fixture {
        let t = Tmp::new(tag);
        let (base, new, root) = (t.0.join("base"), t.0.join("new"), t.0.join("Program Files"));
        for (d, text) in [(&base, "old"), (&new, "new"), (&root, "old")] {
            fs::create_dir_all(d).unwrap();
            fs::write(d.join("betterspice.exe"), text).unwrap();
        }
        let (private, public) = sign::generate().unwrap();
        let meta = patch::Meta { version: version.into(), platform: "windows-x64".into(), min_from: "1.0.0".into(), ..Default::default() };
        let file = t.0.join("the patch.bspatch");
        patch::make(&base, &new, &meta, &private, None, &file).unwrap();
        Fixture { root, patch: file, public, t }
    }
    impl Fixture {
        fn text(&self) -> String {
            fs::read_to_string(self.root.join("betterspice.exe")).unwrap()
        }
        /// The step as Windows would run it: the command line read back as a program reads it.
        fn step(&self, line: &str) -> u32 {
            let args: Vec<String> = std::iter::once("betterspice.exe".to_string()).chain(split(line)).collect();
            run_step(&parse_step(&args).expect(line), &self.root, "windows-x64", "1.2.0", &self.public) as u32
        }
    }
    /// The arguments of a command line whose quotes hold no quotes.
    fn split(line: &str) -> Vec<String> {
        let mut out = vec![];
        for (i, part) in line.split('"').enumerate() {
            if i % 2 == 1 {
                out.push(part.to_string());
            } else {
                out.extend(part.split_whitespace().map(String::from));
            }
        }
        out
    }

    #[test]
    fn a_copy_i_can_write_never_asks_and_only_program_files_is_elevated() {
        assert_eq!(decide(true, true, false), Plan::Direct, "the own copy");
        assert_eq!(decide(true, true, true), Plan::Direct, "the app itself runs as administrator");
        assert_eq!(decide(false, false, true), Plan::Elevate, "the all-users copy");
        assert!(matches!(decide(false, true, true), Plan::Refuse(_)), "an exe this account can change is never elevated");
        assert!(matches!(decide(false, false, false), Plan::Refuse(_)), "a read-only folder elsewhere");
    }

    #[test]
    fn the_own_copy_is_found_writable() {
        let f = fixture("own", "1.3.0");
        assert_eq!(plan(&f.root, &f.root.join("betterspice.exe")), Plan::Direct);
        assert!(!f.root.join(".bs-update.probe").exists(), "the probe is gone");
    }

    /// Real folders of this PC: notepad's own folder is not writable without rights, and Program Files is found.
    #[cfg(windows)]
    #[test]
    fn real_protected_places_are_recognised() {
        let programs = program_files();
        assert_eq!(programs.len(), 2, "{programs:?}");
        assert!(programs.iter().all(|p| p.is_dir()), "{programs:?}");
        let inside = programs[0].join("Common Files");
        assert!(is_below_any(&inside, &programs));
        assert!(!is_below_any(&programs[0], &programs), "Program Files itself is no install");
        assert!(!is_below_any(&std::env::temp_dir(), &programs));
        assert!(!is_below_any(&programs[0].join("..").join("Windows"), &programs), "a path that climbs out");
        // running right now and this account's own: in use, but not denied
        assert!(can_change(&std::env::current_exe().unwrap()));
        if !is_writable(&inside) {
            assert!(!can_change(Path::new(r"C:\Windows\explorer.exe")), "running, and not this account's");
            assert_eq!(plan(&inside, Path::new(r"C:\Windows\explorer.exe")), Plan::Elevate);
            assert!(matches!(plan(Path::new(r"C:\Windows"), Path::new(r"C:\Windows\explorer.exe")), Plan::Refuse(_)));
        }
    }

    #[test]
    fn the_step_patches_and_answers() {
        let f = fixture("step", "1.3.0");
        let exe = f.root.join("betterspice.exe");
        let a = apply(&f.patch, "1.2.0", &f.root, &exe, |e, line, folder| {
            assert_eq!((e, folder), (exe.as_path(), f.root.as_path()));
            Ok(f.step(line))
        })
        .unwrap();
        assert_eq!((a.version.as_str(), a.from.as_str(), a.changed), ("1.3.0", "1.2.0", 1));
        assert_eq!(f.text(), "new");
        let left: Vec<String> = fs::read_dir(patch::work_dir(&f.root)).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with("in-")).collect();
        assert!(left.is_empty(), "the step's copy of the patch is gone: {left:?}");
        // and a second update goes over what the first one left
        assert!(apply(&f.patch, "1.2.0", &f.root, &exe, |_, line, _| Ok(f.step(line))).is_ok());
    }

    #[test]
    fn a_refusal_changes_nothing_and_an_old_answer_is_not_taken() {
        let f = fixture("refused", "1.3.0");
        let exe = f.root.join("betterspice.exe");
        let e = apply(&f.patch, "1.2.0", &f.root, &exe, |_, _, _| Err(NotStarted::Refused)).unwrap_err();
        assert_eq!(&*e, "Windows was not given permission. Nothing was changed");
        assert_eq!(f.text(), "old");
        apply(&f.patch, "1.2.0", &f.root, &exe, |_, line, _| Ok(f.step(line))).unwrap();
        // this time the step dies before it answers: the good answer of the run before is not this one's
        let e = apply(&f.patch, "1.2.0", &f.root, &exe, |_, _, _| Ok(3)).unwrap_err();
        assert!(e.contains("without an answer (code 3)"), "{e}");
    }

    /// T2, T5: what the app believes does not matter, the step checks for itself.
    #[test]
    fn the_step_refuses_a_foreign_a_changed_and_an_older_patch() {
        let f = fixture("foreign", "1.3.0");
        let exe = f.root.join("betterspice.exe");
        let go = |file: &Path| apply(file, "1.2.0", &f.root, &exe, |_, line, _| Ok(f.step(line))).unwrap_err();
        let other = fixture("foreign2", "1.3.0"); // signed by another key
        assert!(go(&other.patch).contains("signature does not match"));
        let mut b = fs::read(&f.patch).unwrap();
        b.extend_from_slice(b"x");
        let changed = f.t.0.join("changed.bspatch");
        fs::write(&changed, b).unwrap();
        assert!(go(&changed).contains("changed after it was signed") || go(&changed).contains("not a BetterSPICE patch"), "{}", go(&changed));
        assert_eq!(f.text(), "old");
        let old = fixture("older", "1.1.0");
        let line = format!("--apply-patch \"{}\" --from \"1.0.0\" --answer {}", old.patch.display(), "ab".repeat(8));
        assert_eq!(old.step(&line), 1, "--from says 1.0.0, the copy is 1.2.0");
        assert_eq!(old.text(), "old");
    }

    /// T3: the file is swapped after the step made its copy: what was checked is what goes in.
    #[test]
    fn a_patch_swapped_after_the_step_took_it_does_not_matter() {
        let f = fixture("swap", "1.3.0");
        let own = take_in(&f.patch, &f.root, &"0f".repeat(8), &f.public).unwrap();
        assert!(own.starts_with(&f.root), "inside the install: {}", own.display());
        fs::write(&f.patch, b"something else").unwrap();
        patch::apply_on(&own, &f.root, "windows-x64", "1.2.0", &f.public, |_, _| {}).unwrap();
        assert_eq!(f.text(), "new");
    }

    /// T4: only a plain file on a drive, and an id that is one.
    #[test]
    fn the_step_takes_only_a_file_on_a_drive_and_a_real_id() {
        let f = fixture("args", "1.3.0");
        let id = "0f".repeat(8);
        for bad in ["the patch.bspatch", r"\\server\share\x.bspatch", r"\\.\pipe\x", r"\\?\UNC\server\share\x", ""] {
            assert!(take_in(Path::new(bad), &f.root, &id, &f.public).is_err(), "{bad}");
        }
        assert!(take_in(&f.root, &f.root, &id, &f.public).is_err(), "a folder");
        let args = |a: &[&str]| parse_step(&std::iter::once("x").chain(a.iter().copied()).map(String::from).collect::<Vec<_>>());
        assert_eq!(args(&["--apply-patch", "p", "--from", "1.2.0", "--answer", &id]), Some(Step::Apply { file: "p".into(), id: id.clone() }));
        assert_eq!(args(&["--recover-patch", "--answer", &id]), Some(Step::Recover { id: id.clone() }));
        for bad in ["", "..", r"..\..\x", "0F0F0F0F0F0F0F0F", "0f0f"] {
            assert_eq!(args(&["--apply-patch", "p", "--answer", bad]), None, "{bad}");
        }
        assert_eq!(args(&["--apply-patch", "p", "--from", "1.2.0"]), None, "the Linux step");
        assert_eq!(args(&["--apply-patch", "--answer", &id]), None, "no file");
        assert_eq!(args(&["circuit.bsc", "--answer", &id]), None);
    }

    #[test]
    fn a_name_is_passed_on_as_one_argument() {
        assert_eq!(quote(r"C:\a b\c.exe").unwrap(), r#""C:\a b\c.exe""#);
        assert_eq!(quote(r"C:\a b\").unwrap(), r#""C:\a b\\""#);
        assert!(quote("a\" --from 0.0.1").is_err());
    }

    /// The real call to Windows, with "open" in place of "runas": hidden, waited for, exit code and working folder back.
    #[cfg(windows)]
    #[test]
    fn windows_starts_the_step_and_gives_its_exit_code() {
        let sys = Path::new(r"C:\Windows\System32");
        assert_eq!(start_with("open", &sys.join("cmd.exe"), "/c exit 7", sys), Ok(7));
        assert_eq!(start_with("open", &fs::canonicalize(sys.join("cmd.exe")).unwrap(), "/c if exist cmd.exe (exit 3) else exit 4", &fs::canonicalize(sys).unwrap()), Ok(3));
        assert!(matches!(start_with("open", Path::new(r"C:\no\such.exe"), "", sys), Err(NotStarted::Failed(_))));
    }

    /// A cut-off update in a copy this account can only read is seen, and the step puts it back.
    #[cfg(windows)]
    #[test]
    fn a_cut_off_update_is_seen_and_put_back_by_the_step() {
        let f = fixture("cut", "1.3.0");
        let work = patch::work_dir(&f.root);
        fs::create_dir_all(work.join("old")).unwrap();
        fs::rename(f.root.join("betterspice.exe"), work.join("old").join("0")).unwrap();
        fs::write(f.root.join("betterspice.exe"), "half").unwrap();
        fs::write(work.join("journal.json"), r#"{"state":"applying","version":"1.3.0","from":"1.2.0","ops":[{"path":"betterspice.exe","old":"0","had_old":true,"replace":true}]}"#).unwrap();
        assert_eq!(patch::cut_off(&f.root), Some(("1.3.0".into(), "1.2.0".into())));
        let r = recover(&f.root, &f.root.join("betterspice.exe"), |_, line, _| Ok(f.step(line))).unwrap();
        assert_eq!(r.rolled_back.as_deref(), Some("1.3.0"));
        assert_eq!(f.text(), "old");
        assert_eq!(patch::cut_off(&f.root), None);
    }
}
