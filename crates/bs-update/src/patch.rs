//! A patch: the files that changed between two installs, a signed list of them, and a safe way to put them in place.
//!
//! The file is a zip (possibly appended to the bs-patch program, a zip reader doesn't mind):
//!   patch.json   Manifest: version, platform, the lowest version it applies to, every file with size and SHA-256, and
//!                the program in front (size and SHA-256); the file must end where the zip ends
//!   patch.sig    Ed25519 signature of patch.json's exact bytes
//!   files/...    the new files
//!
//! Patches are cumulative: they carry every file that differs from `min_from`, and files that already match are left
//! alone, so a newer patch also works on any version in between, and running one twice changes nothing.
//!
//! apply: check the signature and the version; unpack and check every file beside the install (nothing has changed so far,
//! a bad file stops here); note what is about to happen in a journal; move each old file aside and the new one in (Windows
//! lets a running exe be renamed); check the result. Any failure puts everything back. If the PC dies half way, the next
//! `recover` (every start of the app, and every run of bs-patch) sees the unfinished journal and puts everything back.
//! Never touched: the model library, the installers' own files.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};

use crate::{sign, version, APP};

/// Why a patch could not be made, read or applied: one plain message for the person (the app's update dialog, bs-patch's
/// output). A small type (not a bare `String`), as `FmeaError` in bs-cli: it shows as the message itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatchError(String);

impl std::fmt::Display for PatchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PatchError {}

/// The message as text (`e.contains(..)`, `&*e`), as the `String` error read before.
impl std::ops::Deref for PatchError {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}

impl From<String> for PatchError {
    fn from(message: String) -> PatchError {
        PatchError(message)
    }
}

impl From<&str> for PatchError {
    fn from(message: &str) -> PatchError {
        PatchError(message.to_string())
    }
}

/// Back to the plain message, for the callers that answer with a `String` error.
impl From<PatchError> for String {
    fn from(e: PatchError) -> String {
        e.0
    }
}

pub const FORMAT: u32 = 1;
const MANIFEST: &str = "patch.json";
const SIGNATURE: &str = "patch.sig";
const FILES: &str = "files/";
/// The patch's working folder, inside the install so that a rename never crosses a disk.
pub const WORK_DIR: &str = ".bs-update";
const JOURNAL: &str = "journal.json";
const LAST: &str = "last.json";
const LOCK: &str = "lock";
/// Never in a patch and never changed by one: the model library comes and goes on its own (3 GB), `uninstall.exe` is
/// written by the setup itself, `prereq` holds other people's installers, `update.json` is this copy's own access token
/// for the update check (a build tree that carries one made a patch that published the token, and a tree without one
/// made a patch that deleted every copy's token).
const LEFT_ALONE: &[&str] = &["models", "prereq", "uninstall.exe", UPDATE_CONFIG, WORK_DIR];
const UPDATE_CONFIG: &str = "update.json";
/// A file another program has open for a moment (an antivirus scan) gets this many tries, 300 ms apart.
const RENAME_TRIES: u32 = 8;
/// The signed list is read whole before its signature is checked, so its size is capped first: 2 MiB, about nine times
/// the largest real one measured (the 1.1.0 Windows patch's `patch.json`: 1,161 files, 221,990 bytes). A real list holds
/// a few hundred bytes per file; the margin covers a much larger install without letting a file claim memory.
const MAX_MANIFEST: u64 = 2 * 1024 * 1024;
/// The signature member is 128 hex characters (Ed25519's 64 bytes); 4 KiB is a wide margin, and the same read is
/// capped.
const MAX_SIGNATURE: u64 = 4 * 1024;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct FileEntry {
    pub path: String,
    pub size: u64,
    pub sha256: String,
    /// Unix permissions of a file that is new; a file that exists keeps its own
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<u32>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Manifest {
    pub format: u32,
    pub app: String,
    pub version: String,
    pub commit: String,
    pub date: String,
    pub notes: String,
    /// windows-x64, linux-deb-x86_64, linux-arch-x86_64
    pub platform: String,
    /// the lowest installed version this patch applies to
    pub min_from: String,
    pub files: Vec<FileEntry>,
    pub remove: Vec<String>,
    /// The program in front of the zip (`make` with a runner), so the signature covers every byte of the file. None:
    /// nothing may be in front.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runner: Option<Runner>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Runner {
    pub size: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, Default)]
pub struct Meta {
    pub version: String,
    pub commit: String,
    pub date: String,
    pub notes: String,
    pub platform: String,
    pub min_from: String,
}

/// This PC's platform, as patches and packages name it. `pacman` / `dpkg` own the exe on Linux.
pub fn platform_of(exe: &Path) -> String {
    if cfg!(windows) {
        return "windows-x64".into();
    }
    if cfg!(target_os = "macos") {
        return if cfg!(target_arch = "aarch64") { "macos-arm64".into() } else { "macos-x64".into() };
    }
    let owned_by = |tool: &str, arg: &str| {
        std::process::Command::new(tool).arg(arg).arg(exe).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
    };
    let s = exe.to_string_lossy();
    if s.starts_with("/nix/store/") {
        "linux-nix-x86_64".into()
    } else if owned_by("pacman", "-Qo") {
        "linux-arch-x86_64".into()
    } else if owned_by("dpkg", "-S") {
        "linux-deb-x86_64".into()
    } else {
        "linux-x86_64".into()
    }
}

/// A path Windows accepts at any length (examples can be deeper than 260 characters). Elsewhere, the absolute path.
fn long_path(p: &Path) -> io::Result<PathBuf> {
    let abs = std::path::absolute(p)?;
    if !cfg!(windows) {
        return Ok(abs);
    }
    let s = abs.to_string_lossy();
    Ok(PathBuf::from(if s.starts_with(r"\\?\") {
        s.into_owned()
    } else if let Some(unc) = s.strip_prefix(r"\\") {
        format!(r"\\?\UNC\{unc}")
    } else {
        format!(r"\\?\{s}")
    }))
}

/// `rel` under `root`, or an error for anything that could climb out of it. Forward slashes in the patch.
fn under(root: &Path, rel: &str) -> Result<PathBuf, PatchError> {
    let mut p = root.to_path_buf();
    if rel.is_empty() {
        return Err("an empty file name in the patch".into());
    }
    for part in rel.split('/') {
        if part.is_empty() || part == "." || part == ".." || part.contains(['\\', ':', '\0']) {
            return Err(format!("the patch names a file outside the install: {rel}").into());
        }
        p.push(part);
    }
    let first = rel.split('/').next().unwrap_or("");
    if LEFT_ALONE.iter().any(|x| x.eq_ignore_ascii_case(first)) {
        return Err(format!("the patch names a file it may not change: {rel}").into());
    }
    Ok(p)
}

fn sha256_reader(r: &mut impl Read) -> io::Result<String> {
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = r.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(sign::hex(&h.finalize()))
}

pub fn sha256_file(p: &Path) -> io::Result<String> {
    sha256_reader(&mut fs::File::open(p)?)
}

fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, PathBuf>) -> io::Result<()> {
    for e in fs::read_dir(dir)? {
        let e = e?;
        let p = e.path();
        let rel = p.strip_prefix(root).unwrap_or(&p).components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
        if dir == root && LEFT_ALONE.iter().any(|x| x.eq_ignore_ascii_case(&rel)) {
            continue;
        }
        if e.file_type()?.is_dir() {
            walk(root, &p, out)?;
        } else {
            out.insert(rel, p);
        }
    }
    Ok(())
}

fn tree(root: &Path) -> Result<BTreeMap<String, PathBuf>, PatchError> {
    let r = long_path(root).map_err(|e| format!("{}: {e}", root.display()))?;
    let mut out = BTreeMap::new();
    walk(&r, &r, &mut out).map_err(|e| format!("{}: {e}", root.display()))?;
    Ok(out)
}

#[cfg(unix)]
fn mode_of(p: &Path) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(p).ok().map(|m| m.permissions().mode() & 0o777)
}
#[cfg(not(unix))]
fn mode_of(_p: &Path) -> Option<u32> {
    None
}

/// Build the patch from two unpacked installs. `runner`: the bs-patch program, put in front of the zip to make a file
/// that patches when it is run. Returns what went in.
pub fn make(base: &Path, new: &Path, meta: &Meta, private_key: &str, runner: Option<&Path>, out: &Path) -> Result<Manifest, PatchError> {
    let (old, cur) = (tree(base)?, tree(new)?);
    let mut files = vec![];
    for (rel, p) in &cur {
        let hash = sha256_file(p).map_err(|e| format!("{rel}: {e}"))?;
        let same = match old.get(rel) {
            Some(q) => sha256_file(q).map_err(|e| format!("{rel}: {e}"))? == hash,
            None => false,
        };
        if !same {
            let size = fs::metadata(p).map_err(|e| format!("{rel}: {e}"))?.len();
            files.push(FileEntry { path: rel.clone(), size, sha256: hash, mode: mode_of(p) });
        }
    }
    let remove: Vec<String> = old.keys().filter(|k| !cur.contains_key(*k)).cloned().collect();
    let runner_entry = match runner {
        Some(r) => Some(Runner { size: fs::metadata(r).map_err(|e| format!("{}: {e}", r.display()))?.len(), sha256: sha256_file(r).map_err(|e| format!("{}: {e}", r.display()))? }),
        None => None,
    };
    let manifest = Manifest { format: FORMAT, app: APP.into(), version: meta.version.clone(), commit: meta.commit.clone(), date: meta.date.clone(), notes: meta.notes.clone(), platform: meta.platform.clone(), min_from: meta.min_from.clone(), files, remove, runner: runner_entry };
    let text = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    let signature = sign::sign(&text, private_key)?;

    let tmp = out.with_extension("zip.part");
    {
        // The program first, so that the zip's offsets count from the start of the file. Counted from the zip's own start,
        // a zip smaller than the program sends the reader into the program, which holds the same signatures in its code.
        let mut f = fs::File::create(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
        if let Some(r) = runner {
            io::copy(&mut fs::File::open(r).map_err(|e| format!("{}: {e}", r.display()))?, &mut f).map_err(|e| format!("{}: {e}", tmp.display()))?;
        }
        let mut z = zip::ZipWriter::new(f);
        let deflate = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).compression_level(Some(9)).large_file(true);
        let err = |e: zip::result::ZipError| e.to_string();
        z.start_file(MANIFEST, deflate).map_err(err)?;
        z.write_all(&text).map_err(|e| e.to_string())?;
        z.start_file(SIGNATURE, deflate).map_err(err)?;
        z.write_all(signature.as_bytes()).map_err(|e| e.to_string())?;
        for f in &manifest.files {
            z.start_file(format!("{FILES}{}", f.path), deflate).map_err(err)?;
            io::copy(&mut fs::File::open(&cur[&f.path]).map_err(|e| format!("{}: {e}", f.path))?, &mut z).map_err(|e| format!("{}: {e}", f.path))?;
        }
        z.finish().map_err(err)?.sync_all().map_err(|e| format!("{}: {e}", tmp.display()))?;
    }
    let result = fs::rename(&tmp, out);
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map_err(|e| format!("{}: {e}", out.display()))?;
    #[cfg(unix)]
    if runner.is_some() {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(out, fs::Permissions::from_mode(0o755));
    }
    Ok(manifest)
}

fn open_zip(path: &Path) -> Result<zip::ZipArchive<fs::File>, PatchError> {
    let f = fs::File::open(long_path(path).unwrap_or_else(|_| path.to_path_buf())).map_err(|e| format!("{}: {e}", path.display()))?;
    zip::ZipArchive::new(f).map_err(|_| format!("{} is not a BetterSPICE patch", path.display()).into())
}

/// Read the zip member `name`, refusing one larger than `most` bytes by its stated size before it is held in memory (and
/// again after reading, in case the entry's header understates it).
fn read_member<R: Read + Seek>(z: &mut zip::ZipArchive<R>, name: &str, most: u64) -> Result<Vec<u8>, PatchError> {
    let e = z.by_name(name).map_err(|_| format!("this is not a BetterSPICE patch (no {name})"))?;
    if e.size() > most {
        return Err(format!("{name} in this patch is {} bytes, larger than the {most} bytes a patch's {name} can have: this file is not a BetterSPICE patch. Nothing was installed", e.size()).into());
    }
    let mut v = Vec::with_capacity(e.size() as usize);
    e.take(most + 1).read_to_end(&mut v).map_err(|e| format!("the patch can't be read: {e}"))?;
    if v.len() as u64 > most {
        return Err(format!("{name} in this patch is larger than the {most} bytes a patch's {name} can have: this file is not a BetterSPICE patch. Nothing was installed").into());
    }
    Ok(v)
}

/// The patch's list, its signature checked. Nothing else in the file is trusted until it matches this list.
pub fn read(path: &Path, public_key: &str) -> Result<Manifest, PatchError> {
    let mut z = open_zip(path)?;
    let text = read_member(&mut z, MANIFEST, MAX_MANIFEST)?;
    let signature = read_member(&mut z, SIGNATURE, MAX_SIGNATURE)?;
    if !sign::verify(&text, &String::from_utf8_lossy(&signature), public_key) {
        return Err("the patch's signature does not match: it was not made by the BetterSPICE release build, or it was changed. Nothing was installed".into());
    }
    let m: Manifest = serde_json::from_slice(&text).map_err(|e| format!("the patch's list can't be read: {e}"))?;
    if m.format != FORMAT {
        return Err(format!("this patch is in a newer format ({}): install it with a setup instead", m.format).into());
    }
    if m.app != APP {
        return Err(format!("this patch is for another program ({})", m.app).into());
    }
    whole_file_signed(path, &mut z, m.runner.as_ref())?;
    Ok(m)
}

/// Are the bytes in front of the zip exactly the program the signed list names (none when it names none)? The zip's
/// first entry starts where the front ends.
fn whole_file_signed(path: &Path, z: &mut zip::ZipArchive<fs::File>, runner: Option<&Runner>) -> Result<(), PatchError> {
    const CHANGED: &str = "the patch file was changed after it was signed. Nothing was installed";
    let mut front = u64::MAX;
    for i in 0..z.len() {
        match z.by_index_raw(i) {
            Ok(e) => front = front.min(e.header_start()),
            Err(_) => return Err(CHANGED.into()),
        }
    }
    let ok = match runner {
        None if front > 0 => return Err("this patch is from before 1.2.0 and can't be checked. Nothing was installed. Use the full setup".into()),
        None => true,
        Some(r) => {
            front == r.size
                && fs::File::open(long_path(path).unwrap_or_else(|_| path.to_path_buf())).and_then(|f| sha256_reader(&mut f.take(r.size))).is_ok_and(|h| h == r.sha256)
        }
    };
    if ok && ends_where_the_zip_ends(path) { Ok(()) } else { Err(CHANGED.into()) }
}

/// Does the file end with the zip's end record (no comment), right after the central directory it names?
fn ends_where_the_zip_ends(path: &Path) -> bool {
    use std::io::SeekFrom;
    let Ok(mut f) = fs::File::open(long_path(path).unwrap_or_else(|_| path.to_path_buf())) else { return false };
    let mut at = |pos: u64, n: usize| -> Option<Vec<u8>> {
        let mut b = vec![0u8; n];
        f.seek(SeekFrom::Start(pos)).ok()?;
        f.read_exact(&mut b).ok()?;
        Some(b)
    };
    let le = |b: &[u8]| b.iter().rev().fold(0u64, |a, &x| a << 8 | x as u64);
    let Ok(len) = fs::metadata(long_path(path).unwrap_or_else(|_| path.to_path_buf())).map(|m| m.len()) else { return false };
    let Some(end) = len.checked_sub(22).and_then(|p| at(p, 22)) else { return false };
    if end[..4] != *b"PK" || le(&end[20..22]) != 0 {
        return false;
    }
    let (size, off) = (le(&end[12..16]), le(&end[16..20]));
    if size != 0xFFFF_FFFF && off != 0xFFFF_FFFF {
        return off.checked_add(size) == Some(len - 22);
    }
    // zip64: the locator sits right before the end record and names a zip64 end record that ends at the locator
    let Some(loc) = len.checked_sub(42).and_then(|p| at(p, 20)) else { return false };
    if loc[..4] != *b"PK" {
        return false;
    }
    let z64 = le(&loc[8..16]);
    let Some(r) = at(z64, 56) else { return false };
    r[..4] == *b"PK"
        && z64.checked_add(12).and_then(|x| x.checked_add(le(&r[4..12]))) == Some(len - 42)
        && le(&r[48..56]).checked_add(le(&r[40..48])) == Some(z64)
}

/// The folder an install keeps its working files in: on Linux the install is `/usr`, and the app's own folder is the
/// `lib/BetterSPICE` in it (its disk is what matters, and `/usr` itself should stay clean).
pub fn work_dir(root: &Path) -> PathBuf {
    for sub in ["lib/BetterSPICE", "lib/betterspice", "lib/better-spice"] {
        let d = root.join(sub);
        if d.is_dir() {
            return d.join(WORK_DIR);
        }
    }
    root.join(WORK_DIR)
}

/// The install's root for this exe: `<root>/betterspice.exe`, or `<root>/bin/betterspice` on Linux.
pub fn root_of(exe: &Path) -> PathBuf {
    let dir = exe.parent().unwrap_or(Path::new(".")).to_path_buf();
    if cfg!(unix) && dir.file_name().is_some_and(|n| n == "bin") {
        if let Some(up) = dir.parent() {
            return up.to_path_buf();
        }
    }
    dir
}

#[derive(Serialize, Deserialize, Debug, Clone)]
struct Op {
    path: String,
    /// where the old file goes, under old/
    old: String,
    had_old: bool,
    /// true: the patch puts a new file here; false: the patch removes it
    replace: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
struct Journal {
    state: String,
    version: String,
    from: String,
    ops: Vec<Op>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Applied {
    pub version: String,
    pub from: String,
    /// files replaced or added
    pub changed: usize,
    pub removed: usize,
    /// already as the patch has them
    pub unchanged: usize,
    /// how many bytes the files grew by (0 in the note of an updater up to 1.2.0)
    #[serde(default)]
    pub grown: i64,
    /// why Windows' list of installed apps still says the old version (crate::installed)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_listed: Option<String>,
}

/// What the last patch left to say, once (the app tells the user after the restart).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Recovered {
    /// a patch was cut off half way and everything was put back: its version
    pub rolled_back: Option<String>,
    /// a patch finished since the last start
    pub finished: Option<Applied>,
    /// a patch was cut off half way and some files could not be put back yet: the journal and the old files are kept, and
    /// the next start (or bs-patch) tries again
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_put_back: Option<NotPutBack>,
    /// the roll back put back a file that was in use (the running app itself): the earlier version runs once the app is
    /// started again
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub start_again: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct NotPutBack {
    /// the version the cut-off patch was going to
    pub version: String,
    /// the version it came from (its full setup sets the copy right in any case)
    pub from: String,
    /// "path: reason" for each file
    pub files: Vec<String>,
}

fn write_journal(work: &Path, j: &Journal) -> Result<(), PatchError> {
    let tmp = work.join("journal.tmp");
    let write = || -> io::Result<()> {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(&serde_json::to_vec_pretty(j).map_err(io::Error::other)?)?;
        f.sync_all()?;
        fs::rename(&tmp, work.join(JOURNAL))
    };
    write().map_err(|e| format!("the patch's journal can't be written in {}: {e}", work.display()).into())
}

fn rename_retry(a: &Path, b: &Path) -> io::Result<()> {
    let mut tries = 0;
    loop {
        match fs::rename(a, b) {
            Ok(()) => return Ok(()),
            Err(e) if tries + 1 >= RENAME_TRIES || e.kind() == io::ErrorKind::NotFound => return Err(e),
            Err(_) => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(300));
            }
        }
    }
}

/// Take the patch's file `p` out of the way: deleted, or, when Windows refuses that (the running exe: the app that rolls a
/// cut-off patch back at its start IS the new betterspice.exe), renamed aside into the working folder, which Windows allows
/// for a running exe. The aside copy goes with the working folder at a later start.
fn take_out(p: &Path, work: &Path, name: &str) -> io::Result<()> {
    if fs::remove_file(p).is_ok() {
        return Ok(());
    }
    let aside = work.join("aside");
    fs::create_dir_all(&aside)?;
    let mut to = aside.join(name);
    let mut n = 0;
    while to.exists() {
        n += 1;
        to = aside.join(format!("{name}.{n}"));
    }
    rename_retry(p, &to)
}

/// Undo a journal's steps, newest first. Safe at any point, and again after a partial run: a step that never ran, or was
/// undone already, finds its old file in place (and no old copy in the working folder).
fn roll_back(root: &Path, work: &Path, ops: &[Op]) -> Vec<String> {
    let mut problems = vec![];
    for op in ops.iter().rev() {
        let Ok(p) = under(root, &op.path) else { continue };
        let old = work.join("old").join(&op.old);
        if op.had_old {
            if old.exists() {
                if p.exists() {
                    if let Err(e) = take_out(&p, work, &op.old) {
                        problems.push(format!("{}: {e}", op.path));
                        continue;
                    }
                }
                if let Err(e) = rename_retry(&old, &p) {
                    problems.push(format!("{}: {e}", op.path));
                }
            }
        } else if op.replace && p.exists() {
            if let Err(e) = take_out(&p, work, &format!("new{}", op.old)) {
                problems.push(format!("{}: {e}", op.path));
            }
        }
    }
    problems
}

/// Run at every start of the app and of bs-patch: finish off what the last patch left. An unfinished journal is rolled
/// back; a finished one has its old files deleted (the running exe's could not be, until now).
pub fn recover(root: &Path) -> Recovered {
    let Ok(root) = long_path(root) else { return Recovered::default() };
    let work = work_dir(&root);
    if !work.is_dir() {
        return Recovered::default();
    }
    // a locked working folder belongs to a patch that is running right now: leave it alone
    let Ok(_lock) = Lock::take(&work) else { return Recovered::default() };
    recover_locked(&root, &work)
}

/// The version an update that was cut off was going to, and the one it came from: for a copy this account can only read,
/// where [`recover`] can do nothing. None while an update runs, and when nothing is left to put back.
pub fn cut_off(root: &Path) -> Option<(String, String)> {
    let work = work_dir(&long_path(root).ok()?);
    // an update that runs right now holds the lock: it opens for nobody else
    if fs::File::open(work.join(LOCK)).is_err_and(|e| e.kind() != io::ErrorKind::NotFound) {
        return None;
    }
    let j: Journal = serde_json::from_slice(&fs::read(work.join(JOURNAL)).ok()?).ok()?;
    (j.state != "done").then_some((j.version, j.from))
}

/// The last patch that finished here, as long as its note is there (a copy this account can only read keeps it).
pub fn last_applied(root: &Path) -> Option<Applied> {
    serde_json::from_slice(&fs::read(work_dir(&long_path(root).ok()?).join(LAST)).ok()?).ok()
}

/// The one lock of a working folder: an OS file lock (share mode 0 on Windows, flock on Unix) held for as long as this value
/// lives. A process that dies lets go of it by itself; a lock file left behind is harmless, the lock is the open handle.
struct Lock {
    file: Option<fs::File>,
    path: PathBuf,
}

impl Lock {
    /// An error: another process holds it (a patch is running), or this account may not write here (`PermissionDenied`).
    fn take(work: &Path) -> io::Result<Lock> {
        let path = work.join(LOCK);
        let mut o = fs::OpenOptions::new();
        o.create(true).write(true).truncate(false);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            o.share_mode(0);
        }
        let file = o.open(&path)?;
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            extern "C" {
                fn flock(fd: i32, op: i32) -> i32;
            }
            // LOCK_EX | LOCK_NB, the same numbers on Linux and macOS
            // SAFETY: a valid open descriptor that lives through the call
            if unsafe { flock(file.as_raw_fd(), 2 | 4) } != 0 {
                return Err(io::ErrorKind::WouldBlock.into());
            }
        }
        Ok(Lock { file: Some(file), path })
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        self.file = None; // let go first: Windows can't delete an open file
        let _ = fs::remove_file(&self.path);
        if let Some(work) = self.path.parent() {
            let _ = fs::remove_dir(work);
        }
    }
}

fn recover_locked(root: &Path, work: &Path) -> Recovered {
    let (root, work) = (root.to_path_buf(), work.to_path_buf());
    let mut out = Recovered::default();
    if let Some(j) = fs::read(work.join(JOURNAL)).ok().and_then(|b| serde_json::from_slice::<Journal>(&b).ok()) {
        if j.state != "done" {
            let aside = |w: &Path| fs::read_dir(w.join("aside")).map(|d| d.count()).unwrap_or(0);
            let before = aside(&work);
            let problems = roll_back(&root, &work, &j.ops);
            if problems.is_empty() {
                out.rolled_back = Some(j.version);
                // a file in use (the running exe itself) had to be moved aside: the old version runs from the next start on
                out.start_again = aside(&work) > before;
            } else {
                // never delete the old files while one is not back: the journal and old/ stay for the next start to retry
                out.not_put_back = Some(NotPutBack { version: j.version, from: j.from, files: problems });
                return out;
            }
        }
    }
    if let Some(a) = fs::read(work.join(LAST)).ok().and_then(|b| serde_json::from_slice::<Applied>(&b).ok()) {
        out.finished = Some(a);
        let _ = fs::remove_file(work.join(LAST));
    }
    clean_work(&work);
    out
}

/// Delete the working folder, or as much of it as Windows lets go of (a running exe's old file stays until the next start).
fn clean_work(work: &Path) {
    let _ = fs::remove_dir_all(work.join("stage"));
    let _ = fs::remove_dir_all(work.join("aside"));
    let _ = fs::remove_file(work.join(JOURNAL));
    let _ = fs::remove_dir_all(work.join("old"));
    let _ = fs::remove_dir(work);
}

fn free_bytes(dir: &Path) -> Option<u64> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        extern "system" {
            fn GetDiskFreeSpaceExW(dir: *const u16, free: *mut u64, total: *mut u64, total_free: *mut u64) -> i32;
        }
        let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut free = 0u64;
        // SAFETY: a zero-terminated path and an out value that lives through the call; the other outs may be null
        let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
        (ok != 0).then_some(free)
    }
    #[cfg(not(windows))]
    {
        let out = std::process::Command::new("df").args(["-Pk"]).arg(dir).output().ok()?;
        let line = String::from_utf8_lossy(&out.stdout).lines().nth(1)?.to_string();
        line.split_whitespace().nth(3)?.parse::<u64>().ok().map(|k| k * 1024)
    }
}

/// Apply `path` to the install at `root`, which is at version `installed`. `progress(done, total)` counts bytes unpacked.
/// A patch older than the copy, or for a copy older than its lowest version, is refused.
pub fn apply(path: &Path, root: &Path, installed: &str, public_key: &str, mut progress: impl FnMut(u64, u64)) -> Result<Applied, PatchError> {
    let m = read(path, public_key)?;
    if let Some(why) = version_refusal(&m, installed) {
        return Err(format!("{why}. Nothing was changed").into());
    }
    apply_checked(path, &m, root, installed, &mut progress)
}

/// [`apply`] that also checks the platform: one read of the patch for the check and the install.
pub fn apply_on(path: &Path, root: &Path, platform: &str, installed: &str, public_key: &str, mut progress: impl FnMut(u64, u64)) -> Result<Applied, PatchError> {
    let m = read(path, public_key)?;
    if let Some(why) = refusal(&m, platform, installed) {
        return Err(format!("{why}. Nothing was changed").into());
    }
    apply_checked(path, &m, root, installed, &mut progress)
}

/// [`apply`] with no version or platform check, the signature still checked: `bs-patch --force` only.
pub fn apply_forced(path: &Path, root: &Path, installed: &str, public_key: &str, mut progress: impl FnMut(u64, u64)) -> Result<Applied, PatchError> {
    let m = read(path, public_key)?;
    apply_checked(path, &m, root, installed, &mut progress)
}

/// Why this patch can't go on this install, in words; None when it can.
pub fn refusal(m: &Manifest, platform: &str, installed: &str) -> Option<String> {
    if m.platform != platform {
        return Some(format!("this patch is for {}, and this copy is {platform}", m.platform));
    }
    version_refusal(m, installed)
}

fn version_refusal(m: &Manifest, installed: &str) -> Option<String> {
    if version::newer(installed, &m.version) {
        return Some(format!("this copy is version {installed}, newer than the patch ({})", m.version));
    }
    if version::newer(&m.min_from, installed) {
        return Some(format!("this patch needs version {} or newer, and this copy is {installed}: use the full setup", m.min_from));
    }
    None
}

fn apply_checked(path: &Path, m: &Manifest, root: &Path, installed: &str, progress: &mut impl FnMut(u64, u64)) -> Result<Applied, PatchError> {
    apply_checked_free(path, m, root, installed, None, progress)
}

/// [`apply_checked`], with `free` giving the free space on the install's disk (None: read it here). A test passes the
/// number a nearly full disk would give; the refusal below is the same one the app uses.
fn apply_checked_free(path: &Path, m: &Manifest, root: &Path, installed: &str, free: Option<u64>, progress: &mut impl FnMut(u64, u64)) -> Result<Applied, PatchError> {
    let root = long_path(root).map_err(|e| format!("{}: {e}", root.display()))?;
    if !root.is_dir() {
        return Err(format!("{} is not a folder", root.display()).into());
    }
    let work = work_dir(&root);
    let denied = |e: &io::Error, what: &Path| {
        if e.kind() == io::ErrorKind::PermissionDenied {
            format!("no permission to change {}: run this as administrator (Linux: with sudo)", what.display())
        } else {
            format!("{}: {e}", what.display())
        }
    };
    fs::create_dir_all(&work).map_err(|e| denied(&e, &work))?;
    let _lock = Lock::take(&work).map_err(|e| match e.kind() {
        io::ErrorKind::PermissionDenied => denied(&e, &work),
        _ => "another update is running on this install: wait for it to finish. Nothing was changed".to_string(),
    })?;
    recover_locked(&root, &work);
    let stage = work.join("stage");
    fs::create_dir_all(&stage).map_err(|e| denied(&e, &work))?;
    fs::create_dir_all(work.join("old")).map_err(|e| denied(&e, &work))?;
    let fail_clean = |msg: PatchError| {
        clean_work(&work);
        msg
    };

    // what really has to change; a file already as the patch has it stays put
    let mut todo = vec![];
    let mut unchanged = 0;
    for f in &m.files {
        let p = under(&root, &f.path).map_err(&fail_clean)?;
        if p.is_file() && sha256_file(&p).map(|h| h == f.sha256).unwrap_or(false) {
            unchanged += 1;
        } else {
            todo.push(f);
        }
    }
    let total: u64 = todo.iter().map(|f| f.size).sum();
    if let Some(free) = free.or_else(|| free_bytes(&root)) {
        // room for the new files beside the old ones
        if free < total + 16 * 1024 * 1024 {
            return Err(fail_clean(format!("not enough free disk space: {} MB needed in {}, {} MB free. Nothing was changed", total / 1_000_000 + 16, root.display(), free / 1_000_000).into()));
        }
    }

    // unpack and check first: until every file has checked, the install is untouched
    let mut z = open_zip(path).map_err(&fail_clean)?;
    let mut done = 0u64;
    progress(0, total);
    for (i, f) in todo.iter().enumerate() {
        let target = stage.join(i.to_string());
        let result = (|| -> Result<(), PatchError> {
            let mut e = z.by_name(&format!("{FILES}{}", f.path)).map_err(|_| format!("the patch has no file {}", f.path))?;
            let mut o = fs::File::create(&target).map_err(|e| denied(&e, &target))?;
            let mut h = Sha256::new();
            let mut buf = vec![0u8; 1 << 20];
            let mut this_file = 0u64;
            loop {
                let n = e.read(&mut buf).map_err(|e| format!("{}: the patch is damaged ({e})", f.path))?;
                if n == 0 {
                    break;
                }
                this_file += n as u64;
                if this_file > f.size {
                    return Err(format!("{}: the patch is damaged (larger than its signed size)", f.path).into());
                }
                h.update(&buf[..n]);
                o.write_all(&buf[..n]).map_err(|e| format!("{}: {e}", f.path))?;
                done += n as u64;
                progress(done, total);
            }
            o.sync_all().map_err(|e| format!("{}: {e}", f.path))?;
            if sign::hex(&h.finalize()) != f.sha256 {
                return Err(format!("{}: the patch is damaged (its contents don't match the signed list)", f.path).into());
            }
            Ok(())
        })();
        result.map_err(|e| fail_clean(format!("{e}. Nothing was changed").into()))?;
    }

    // the change itself, from here on undoable
    let mut ops: Vec<Op> = vec![];
    let size = |p: &Path| fs::metadata(p).map(|m| m.len() as i64).unwrap_or(0);
    let mut grown = 0;
    for (i, f) in todo.iter().enumerate() {
        let p = under(&root, &f.path).map_err(&fail_clean)?;
        grown += f.size as i64 - size(&p);
        ops.push(Op { path: f.path.clone(), old: i.to_string(), had_old: p.exists(), replace: true });
    }
    let mut removed = 0;
    for (i, rel) in m.remove.iter().enumerate() {
        let p = under(&root, rel).map_err(&fail_clean)?;
        if p.exists() {
            ops.push(Op { path: rel.clone(), old: format!("r{i}"), had_old: true, replace: false });
            removed += 1;
            grown -= size(&p);
        }
    }
    let mut journal = Journal { state: "applying".into(), version: m.version.clone(), from: installed.into(), ops: ops.clone() };
    write_journal(&work, &journal).map_err(&fail_clean)?;

    let fail_at: Option<usize> = std::env::var("BS_PATCH_TEST_FAIL_AT").ok().and_then(|s| s.parse().ok());
    let cut_at: Option<usize> = std::env::var("BS_PATCH_TEST_EXIT_AT").ok().and_then(|s| s.parse().ok());
    let step = |n: usize, op: &Op| -> io::Result<()> {
        if fail_at == Some(n) {
            return Err(io::Error::other("test failure"));
        }
        if cut_at == Some(n) {
            std::process::exit(99);
        }
        let p = under(&root, &op.path).map_err(io::Error::other)?;
        if op.had_old {
            rename_retry(&p, &work.join("old").join(&op.old))?;
        }
        if op.replace {
            if let Some(dir) = p.parent() {
                fs::create_dir_all(dir)?;
            }
            let f = &todo[op.old.parse::<usize>().map_err(io::Error::other)?];
            let staged = stage.join(&op.old);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = if op.had_old { mode_of(&work.join("old").join(&op.old)) } else { f.mode };
                if let Some(mode) = mode {
                    fs::set_permissions(&staged, fs::Permissions::from_mode(mode))?;
                }
            }
            let _ = f;
            rename_retry(&staged, &p)?;
        }
        Ok(())
    };
    for (n, op) in ops.iter().enumerate() {
        if let Err(e) = step(n, op) {
            let problems = roll_back(&root, &work, &ops);
            let tail = if problems.is_empty() { "Everything was put back".to_string() } else { format!("Some files could not be put back: {}", problems.join(", ")) };
            if problems.is_empty() {
                clean_work(&work);
            }
            let why = if e.kind() == io::ErrorKind::PermissionDenied { format!("{e}: is that file open in another program?") } else { e.to_string() };
            return Err(format!("{} could not be replaced ({why}). {tail}", op.path).into());
        }
    }

    // the result, read back from where it now is
    for f in &todo {
        let p = under(&root, &f.path).map_err(&fail_clean)?;
        if sha256_file(&p).ok().as_deref() != Some(&f.sha256) {
            let problems = roll_back(&root, &work, &ops);
            let tail = if problems.is_empty() { "Everything was put back".to_string() } else { format!("Some files could not be put back: {}", problems.join(", ")) };
            return Err(format!("{} did not read back as it was written. {tail}", f.path).into());
        }
    }
    journal.state = "done".into();
    write_journal(&work, &journal)?;
    let applied = Applied { version: m.version.clone(), from: installed.into(), changed: todo.len(), removed, unchanged, grown, not_listed: None };
    let _ = fs::write(work.join(LAST), serde_json::to_vec_pretty(&applied).unwrap_or_default());
    let _ = fs::remove_dir_all(&stage);
    let _ = fs::remove_file(work.join(JOURNAL));
    let _ = fs::remove_dir_all(work.join("old")); // (a running exe's old file stays until the next start's recover)
    Ok(applied)
}

/// The .app this exe is in: `<...>/BetterSPICE.app/Contents/MacOS/betterspice`.
pub fn app_bundle_of(exe: &Path) -> Option<PathBuf> {
    exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")).map(Path::to_path_buf)
}

/// Is this app in the temporary place macOS runs a quarantined download from? That copy is read-only, and the app on
/// the next start is not the one the user sees, so it may not update itself there.
fn is_translocated(path: &Path) -> bool {
    path.to_string_lossy().contains("/AppTranslocation/")
}

/// Replace a Mac app with the one in `archive` (a .tar.gz holding one .app). A signed bundle can't be patched file by file: the
/// signature seals every file in it. The new one is unpacked and checked beside the old, the two change places by rename, and
/// any failure leaves the old one where it was. macOS lets a running app be renamed: it keeps its old code until it is restarted.
pub fn replace_app_bundle(archive: &Path, target: &Path) -> Result<(), PatchError> {
    if is_translocated(target) {
        return Err("macOS is running this copy from a temporary read-only place. Move BetterSPICE to Applications, start it from there and update again. Nothing was changed".into());
    }
    let parent = target.parent().ok_or("the app has no folder")?;
    let stage = parent.join(".BetterSPICE-update");
    let old = parent.join(".BetterSPICE-old.app");
    let _ = fs::remove_dir_all(&stage);
    let _ = fs::remove_dir_all(&old);
    fs::create_dir_all(&stage).map_err(|e| format!("{} can't be written ({e}): move BetterSPICE to a folder you can change, such as Applications. Nothing was changed", parent.display()))?;
    let result = (|| -> Result<(), PatchError> {
        let st = std::process::Command::new("tar").arg("-xzf").arg(archive).arg("-C").arg(&stage).stderr(std::process::Stdio::null()).status().map_err(|e| format!("tar did not start: {e}"))?;
        if !st.success() {
            return Err("the downloaded app can't be unpacked. Nothing was changed".into());
        }
        let new = fs::read_dir(&stage).map_err(|e| e.to_string())?.filter_map(|e| e.ok()).map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "app")).ok_or("the download holds no app. Nothing was changed")?;
        if !new.join("Contents").join("MacOS").is_dir() {
            return Err("the download is no complete app. Nothing was changed".into());
        }
        if cfg!(target_os = "macos") {
            let st = std::process::Command::new("codesign").args(["--verify", "--deep", "--strict"]).arg(&new).stderr(std::process::Stdio::null()).status().map_err(|e| format!("codesign did not start: {e}"))?;
            if !st.success() {
                return Err("the downloaded app's signature does not hold. Nothing was changed".into());
            }
        }
        fs::rename(target, &old).map_err(|e| format!("{} can't be moved ({e}). Nothing was changed", target.display()))?;
        if let Err(e) = fs::rename(&new, target) {
            let back = fs::rename(&old, target);
            return Err(format!("the new app can't be put in place ({e}). {}", if back.is_ok() { "The old one is back" } else { "The old one is at .BetterSPICE-old.app beside it" }).into());
        }
        Ok(())
    })();
    let _ = fs::remove_dir_all(&stage);
    if result.is_ok() {
        let _ = fs::remove_dir_all(&old);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tmp(PathBuf);
    impl Tmp {
        fn new(tag: &str) -> Tmp {
            let mut seed = [0u8; 8];
            getrandom::getrandom(&mut seed).unwrap();
            let d = std::env::temp_dir().join(format!("bs-update-{tag}-{}", sign::hex(&seed)));
            fs::create_dir_all(&d).unwrap();
            Tmp(d)
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn put(root: &Path, rel: &str, text: &str) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }
    fn get(root: &Path, rel: &str) -> String {
        fs::read_to_string(root.join(rel)).unwrap()
    }
    fn meta() -> Meta {
        Meta { version: "0.2.1".into(), commit: "abc".into(), date: "2026-11-07".into(), notes: "n".into(), platform: "windows-x64".into(), min_from: "0.2.0".into() }
    }

    struct Fixture {
        _t: Tmp,
        install: PathBuf,
        patch: PathBuf,
        public: String,
    }
    /// old install, a patch made from it to the new one, and a copy of the old install to patch
    fn fixture(runner: Option<&[u8]>) -> Fixture {
        let t = Tmp::new("fix");
        let (base, new, install) = (t.0.join("base"), t.0.join("new"), t.0.join("install"));
        for (root, app, gone, extra) in [(&base, "old exe", true, false), (&new, "new exe", false, true)] {
            put(root, "betterspice.exe", app);
            put(root, "examples/same.bsc", "same");
            put(root, "examples/Схема/имя с пробелом.bsc", if extra { "new unicode" } else { "old unicode" });
            if gone {
                put(root, "examples/gone.bsc", "bye");
            }
            if extra {
                put(root, "examples/deep/added.bsc", "added");
            }
        }
        for (rel, text) in [("betterspice.exe", "old exe"), ("examples/same.bsc", "same"), ("examples/Схема/имя с пробелом.bsc", "old unicode"), ("examples/gone.bsc", "bye"), ("models/keep.lib", "library"), ("uninstall.exe", "un"), ("my-notes.txt", "mine")] {
            put(&install, rel, text);
        }
        let (private, public) = sign::generate().unwrap();
        let patch = t.0.join("p.bspatch");
        let runner_file = runner.map(|r| {
            let f = t.0.join("runner.bin");
            fs::write(&f, r).unwrap();
            f
        });
        let m = make(&base, &new, &meta(), &private, runner_file.as_deref(), &patch).unwrap();
        assert_eq!(m.files.len(), 3, "only what changed: {:?}", m.files);
        assert_eq!(m.remove, vec!["examples/gone.bsc".to_string()]);
        Fixture { _t: t, install, patch, public }
    }
    fn assert_patched(d: &Path) {
        assert_eq!(get(d, "betterspice.exe"), "new exe");
        assert_eq!(get(d, "examples/Схема/имя с пробелом.bsc"), "new unicode");
        assert_eq!(get(d, "examples/deep/added.bsc"), "added");
        assert_eq!(get(d, "examples/same.bsc"), "same");
        assert!(!d.join("examples/gone.bsc").exists());
        assert_eq!(get(d, "models/keep.lib"), "library");
        assert_eq!(get(d, "uninstall.exe"), "un");
        assert_eq!(get(d, "my-notes.txt"), "mine", "a file the patch doesn't know stays");
    }
    fn assert_original(d: &Path) {
        assert_eq!(get(d, "betterspice.exe"), "old exe");
        assert_eq!(get(d, "examples/Схема/имя с пробелом.bsc"), "old unicode");
        assert_eq!(get(d, "examples/gone.bsc"), "bye");
        assert!(!d.join("examples/deep/added.bsc").exists());
        assert!(!d.join(WORK_DIR).exists(), "no working folder left");
    }

    #[test]
    fn patches_and_a_second_run_changes_nothing() {
        let f = fixture(None);
        let a = apply(&f.patch, &f.install, "0.2.0", &f.public, |_, _| {}).unwrap();
        assert_eq!((a.changed, a.removed, a.unchanged), (3, 1, 0));
        assert_patched(&f.install);
        assert_eq!(recover(&f.install).finished.unwrap().version, "0.2.1");
        assert!(!f.install.join(WORK_DIR).exists());
        let b = apply(&f.patch, &f.install, "0.2.1", &f.public, |_, _| {}).unwrap();
        assert_eq!((b.changed, b.removed, b.unchanged), (0, 0, 3));
        assert_patched(&f.install);
    }

    #[test]
    fn works_with_the_program_in_front() {
        let f = fixture(Some(&vec![0x4d; 300_000]));
        apply(&f.patch, &f.install, "0.2.0", &f.public, |_, _| {}).unwrap();
        assert_patched(&f.install);
    }

    /// A real bs-patch has the zip format's own signatures in its code. A zip smaller than the program must still be found
    /// behind it, by the reader as installed copies have it (a small text file alone is about 1 KB; the program 1.1 MB).
    #[test]
    fn a_small_patch_behind_a_program_that_holds_zip_signatures() {
        let t = Tmp::new("small");
        let (base, new, install) = (t.0.join("b"), t.0.join("n"), t.0.join("i"));
        fs::create_dir_all(&base).unwrap();
        put(&new, "notes.txt", "new notes");
        put(&install, "notes.txt", "old notes");
        put(&install, "betterspice.exe", "exe");
        let mut program = vec![0x4d_u8; 1_100_000];
        for (at, sig) in [(182_908, b"PK\x05\x06"), (182_582, b"PK\x06\x06"), (284_965, b"PK\x01\x02"), (705_974, b"PK\x01\x02"), (821_048, b"PK\x01\x02"), (142_501, b"PK\x03\x04")] {
            program[at..at + 4].copy_from_slice(sig);
        }
        let runner = t.0.join("runner.bin");
        fs::write(&runner, &program).unwrap();
        let (private, public) = sign::generate().unwrap();
        let patch = t.0.join("p.exe");
        make(&base, &new, &meta(), &private, Some(&runner), &patch).unwrap();
        assert_eq!(fs::read(&patch).unwrap()[..program.len()], program[..], "the program still runs: it comes first, unchanged");
        let a = apply(&patch, &install, "0.2.1", &public, |_, _| {}).unwrap();
        assert_eq!((a.changed, a.removed, a.unchanged), (1, 0, 0));
        assert_eq!(get(&install, "notes.txt"), "new notes");
        assert_eq!(get(&install, "betterspice.exe"), "exe");
    }

    #[test]
    fn finds_the_app_bundle() {
        assert_eq!(app_bundle_of(Path::new("/Applications/BetterSPICE.app/Contents/MacOS/betterspice")), Some(PathBuf::from("/Applications/BetterSPICE.app")));
        assert_eq!(app_bundle_of(Path::new("/usr/bin/betterspice")), None);
    }

    /// macOS runs a quarantined download from a read-only temporary place; a copy there may not update itself, and the
    /// refusal must name the fix. The path decision is the same on every system.
    #[test]
    fn a_copy_running_from_macos_temporary_place_is_refused() {
        for p in [
            "/private/var/folders/x/9k/AppTranslocation/1234-5678/d/BetterSPICE.app",
            "/private/var/folders/x/9k/AppTranslocation/1234-5678/d/a folder/BetterSPICE.app",
        ] {
            assert!(is_translocated(Path::new(p)), "{p}");
        }
        for p in ["/Applications/BetterSPICE.app", "/Users/me/Applications/BetterSPICE.app", "/private/var/folders/x/9k/d/BetterSPICE.app", "/Users/me/AppTranslocation.app", "C:/Program Files/BetterSPICE"] {
            assert!(!is_translocated(Path::new(p)), "{p}");
        }
        // and the real function refuses at once: the archive does not exist, and nothing is created beside the target
        let t = Tmp::new("translocated");
        let archive = t.0.join("missing.tar.gz");
        let target = PathBuf::from(format!("{}/AppTranslocation/x/d/BetterSPICE.app", t.0.display()));
        let e = replace_app_bundle(&archive, &target).unwrap_err();
        assert!(e.contains("Move BetterSPICE to Applications"), "{e}");
        assert!(!t.0.join("AppTranslocation").exists(), "nothing was created");
    }

    /// A real signed bundle on the Mac (codesign checks it there); elsewhere on Unix the swap and its failures.
    #[cfg(unix)]
    #[test]
    fn replaces_an_app_bundle_or_leaves_it() {
        let t = Tmp::new("app");
        let bundle = |root: &Path, text: &str| {
            let a = root.join("BetterSPICE.app");
            put(&a, "Contents/Info.plist", "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict><key>CFBundleExecutable</key><string>betterspice</string><key>CFBundleIdentifier</key><string>test.bs</string></dict></plist>");
            fs::create_dir_all(a.join("Contents/MacOS")).unwrap();
            fs::copy("/bin/ls", a.join("Contents/MacOS/betterspice")).unwrap();
            put(&a, "Contents/Resources/which.txt", text);
            if cfg!(target_os = "macos") {
                assert!(std::process::Command::new("codesign").args(["-f", "-s", "-"]).arg(&a).status().unwrap().success());
            }
        };
        let (inst, src) = (t.0.join("Applications"), t.0.join("src"));
        fs::create_dir_all(&inst).unwrap();
        fs::create_dir_all(&src).unwrap();
        bundle(&inst, "old");
        bundle(&src, "new");
        let target = inst.join("BetterSPICE.app");
        let archive = t.0.join("new.tar.gz");
        assert!(std::process::Command::new("tar").arg("czf").arg(&archive).arg("-C").arg(&src).arg("BetterSPICE.app").status().unwrap().success());

        // a damaged download: the old one stays, nothing is left beside it
        let bad = t.0.join("bad.tar.gz");
        fs::write(&bad, b"not an archive").unwrap();
        let e = replace_app_bundle(&bad, &target).unwrap_err();
        assert!(e.contains("Nothing was changed"), "{e}");
        assert_eq!(get(&target, "Contents/Resources/which.txt"), "old");

        // macOS's temporary place: refused with words
        let e = replace_app_bundle(&archive, Path::new("/private/var/folders/x/AppTranslocation/y/d/BetterSPICE.app")).unwrap_err();
        assert!(e.contains("Move BetterSPICE to Applications"), "{e}");

        replace_app_bundle(&archive, &target).unwrap();
        assert_eq!(get(&target, "Contents/Resources/which.txt"), "new");
        let left: Vec<_> = fs::read_dir(&inst).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left.len(), 1, "only the app is left: {left:?}");
    }

    #[test]
    fn a_foreign_signature_is_refused() {
        let f = fixture(None);
        let (_, other) = sign::generate().unwrap();
        let e = apply(&f.patch, &f.install, "0.2.0", &other, |_, _| {}).unwrap_err();
        assert!(e.contains("signature"), "{e}");
        assert_original(&f.install);
    }

    /// The manifest member is size-capped before the signature check, so a list much larger than any real one is
    /// refused by its size alone (and is never parsed).
    #[test]
    fn a_manifest_over_the_size_cap_is_refused_before_it_is_read() {
        let t = Tmp::new("big-list");
        let f = t.0.join("big.bspatch");
        {
            let mut w = zip::ZipWriter::new(fs::File::create(&f).unwrap());
            let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            w.start_file(MANIFEST, o).unwrap();
            w.write_all(&vec![b'0'; (MAX_MANIFEST + 1) as usize]).unwrap();
            w.start_file(SIGNATURE, o).unwrap();
            w.write_all(&[b'0'; 128]).unwrap();
            w.finish().unwrap();
        }
        let e = read(&f, "00").unwrap_err();
        assert!(e.contains(MANIFEST) && e.contains("larger"), "{e}");
        assert!(!e.contains("signature"), "the oversized list was read before it was refused: {e}");
    }

    /// The cap leaves room for a real list: a long release note in a valid signed patch still reads.
    #[test]
    fn a_large_real_manifest_still_reads() {
        let t = Tmp::new("long-note");
        let (base, new) = (t.0.join("b"), t.0.join("n"));
        put(&base, "betterspice.exe", "old exe");
        put(&new, "betterspice.exe", "new exe");
        let (private, public) = sign::generate().unwrap();
        let mut m = meta();
        m.notes = "n".repeat(300_000);
        let patch = t.0.join("p.bspatch");
        make(&base, &new, &m, &private, None, &patch).unwrap();
        let got = read(&patch, &public).unwrap();
        assert_eq!(got.notes.len(), 300_000, "a 300 kB list reads");
    }

    #[test]
    fn a_damaged_file_stops_before_anything_changes() {
        let f = fixture(None);
        // one byte flipped in the middle of the compressed files: either the zip's checksum or ours must catch it
        let mut b = fs::read(&f.patch).unwrap();
        let name = format!("{FILES}betterspice.exe");
        // zip 9's `data_start` is an Option only because it is unknown until the entry's local header is read; `by_name`
        // has just read that header, and a patch entry always has one, so the start is known here
        let at = zip::ZipArchive::new(fs::File::open(&f.patch).unwrap()).unwrap().by_name(&name).unwrap().data_start().unwrap() as usize;
        b[at] ^= 0xff;
        fs::write(&f.patch, &b).unwrap();
        assert!(apply(&f.patch, &f.install, "0.2.0", &f.public, |_, _| {}).is_err());
        assert_original(&f.install);
    }

    /// The disk-space refusal, before anything is unpacked: the free space is read from the install's disk in normal use,
    /// and the number a nearly full disk would give is passed in here, so the same check runs.
    #[test]
    fn a_patch_that_does_not_fit_on_the_disk_is_refused() {
        let f = fixture(None);
        let m = read(&f.patch, &f.public).unwrap();
        let e = apply_checked_free(&f.patch, &m, &f.install, "0.2.0", Some(0), &mut |_, _| {}).unwrap_err();
        assert!(e.contains("not enough free disk space"), "{e}");
        assert!(e.contains("Nothing was changed"), "{e}");
        assert_original(&f.install);
        // the same patch with room does install: the refusal came from the free space alone
        apply_checked_free(&f.patch, &m, &f.install, "0.2.0", Some(u64::MAX), &mut |_, _| {}).unwrap();
        assert_patched(&f.install);
    }

    /// The read-back after the renames. A signed list that both writes and removes the same file leaves other bytes in the
    /// install than it promised (the removal takes the file that was just put in place away again), which is what a rename
    /// that goes wrong leaves behind too: the read-back must refuse it and put everything back. No hook in the product
    /// code reaches this path.
    #[test]
    fn a_patch_that_does_not_read_back_as_written_is_refused() {
        let t = Tmp::new("readback");
        let install = t.0.join("install");
        put(&install, "examples/a.bsc", "old one");
        put(&install, "betterspice.exe", "exe");
        let written = t.0.join("written.txt");
        fs::write(&written, "new one").unwrap();
        let m = Manifest {
            format: FORMAT,
            app: APP.into(),
            version: "0.2.1".into(),
            commit: "abc".into(),
            date: "2026-12-12".into(),
            notes: "n".into(),
            platform: "windows-x64".into(),
            min_from: "0.2.0".into(),
            files: vec![FileEntry { path: "examples/a.bsc".into(), size: "new one".len() as u64, sha256: sha256_file(&written).unwrap(), mode: None }],
            remove: vec!["examples/a.bsc".into()],
            runner: None,
        };
        let (private, public) = sign::generate().unwrap();
        let text = serde_json::to_vec_pretty(&m).unwrap();
        let sig = sign::sign(&text, &private).unwrap();
        let patch = t.0.join("p.bspatch");
        zip_with(&text, sig.as_bytes(), &[("examples/a.bsc".to_string(), b"new one".to_vec())], &patch);
        let e = apply(&patch, &install, "0.2.0", &public, |_, _| {}).unwrap_err();
        assert!(e.contains("did not read back as it was written"), "{e}");
        assert!(e.contains("Everything was put back"), "{e}");
        assert_eq!(get(&install, "examples/a.bsc"), "old one", "the old file is back");
        // the refusal keeps its journal for the next start, which then clears the working folder
        let r = recover(&install);
        assert_eq!(r.rolled_back.as_deref(), Some("0.2.1"));
        assert!(!install.join(WORK_DIR).exists(), "the working folder is gone");
    }

    /// The token for the update check lives in `update.json` beside the app. A build tree made from an installer holds one
    /// (with the release token: the patch is a public download), and a tree without one is "the file was removed".
    #[test]
    fn a_patch_never_carries_or_removes_the_update_config() {
        let t = Tmp::new("cfg");
        let (base, with, without, install) = (t.0.join("base"), t.0.join("with"), t.0.join("without"), t.0.join("install"));
        put(&base, "betterspice.exe", "old");
        put(&base, "update.json", "{\"token\":\"OLD\"}");
        put(&with, "betterspice.exe", "new");
        put(&with, "update.json", "{\"token\":\"SECRET-RELEASE-TOKEN\"}");
        put(&without, "betterspice.exe", "new");
        put(&install, "betterspice.exe", "old");
        let (private, public) = sign::generate().unwrap();
        for (tag, new) in [("with", &with), ("without", &without)] {
            let patch = t.0.join(format!("{tag}.bspatch"));
            let m = make(&base, new, &meta(), &private, None, &patch).unwrap();
            assert_eq!(m.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["betterspice.exe"], "{tag}: only the program changed");
            assert!(m.remove.is_empty(), "{tag}: nothing is removed: {:?}", m.remove);
            assert!(!fs::read(&patch).unwrap().windows(20).any(|w| w == b"SECRET-RELEASE-TOKEN"), "{tag}: the token is in the patch file");
            let copy = t.0.join(format!("copy-{tag}"));
            fs::create_dir_all(&copy).unwrap();
            put(&copy, "betterspice.exe", "old");
            put(&copy, "update.json", "{\"token\":\"MINE\"}");
            apply(&patch, &copy, "0.2.0", &public, |_, _| {}).unwrap();
            assert_eq!(get(&copy, "betterspice.exe"), "new");
            assert_eq!(get(&copy, "update.json"), "{\"token\":\"MINE\"}", "{tag}: the copy's own config is untouched");
        }
        assert!(under(&install, "update.json").is_err() && under(&install, "Update.JSON").is_err());
    }

    #[test]
    fn a_climbing_name_is_refused() {
        let root = Path::new("root");
        for bad in ["../x", "a/../../x", "/etc/x", "a//b", r"a\b", "c:/x", "models/x.lib", "uninstall.exe", ".bs-update/x", "MODELS/x"] {
            assert!(under(root, bad).is_err(), "{bad}");
        }
        assert!(under(root, "examples/a b/c.bsc").is_ok());
    }

    #[test]
    fn refusals_say_why() {
        let f = fixture(None);
        let m = read(&f.patch, &f.public).unwrap();
        assert!(refusal(&m, "windows-x64", "0.2.0").is_none());
        assert!(refusal(&m, "windows-x64", "0.2.1").is_none());
        assert!(refusal(&m, "windows-x64", "0.2.2").unwrap().contains("newer"));
        assert!(refusal(&m, "windows-x64", "0.1.0").unwrap().contains("full setup"));
        assert!(refusal(&m, "linux-deb-x86_64", "0.2.0").unwrap().contains("for windows"));
    }

    #[test]
    fn a_cut_off_patch_is_rolled_back_at_the_next_start() {
        // the journal as it stands half way through: first file moved and replaced, the removal not reached
        let f = fixture(None);
        let root = long_path(&f.install).unwrap();
        let work = root.join(WORK_DIR);
        fs::create_dir_all(work.join("old")).unwrap();
        fs::rename(root.join("betterspice.exe"), work.join("old/0")).unwrap();
        fs::write(root.join("betterspice.exe"), "new exe").unwrap();
        let ops = vec![
            Op { path: "betterspice.exe".into(), old: "0".into(), had_old: true, replace: true },
            Op { path: "examples/deep/added.bsc".into(), old: "1".into(), had_old: false, replace: true },
            Op { path: "examples/gone.bsc".into(), old: "r0".into(), had_old: true, replace: false },
        ];
        write_journal(&work, &Journal { state: "applying".into(), version: "0.2.1".into(), from: "0.2.0".into(), ops }).unwrap();
        let r = recover(&f.install);
        assert_eq!(r.rolled_back.as_deref(), Some("0.2.1"));
        assert!(!r.start_again, "nothing was in use");
        assert_original(&f.install);
    }

    /// V5: the app rolls a cut-off patch back at its own start, and the app is the new betterspice.exe, running. Its file
    /// cannot be deleted, only renamed; the old roll_back deleted it, failed, and then threw the old exe away with old/.
    #[cfg(windows)]
    #[test]
    fn a_cut_off_patch_is_rolled_back_while_the_new_exe_runs() {
        let f = fixture(None);
        let root = long_path(&f.install).unwrap();
        let work = root.join(WORK_DIR);
        fs::create_dir_all(work.join("old")).unwrap();
        fs::rename(root.join("betterspice.exe"), work.join("old/0")).unwrap();
        // the new exe in place and running: a copy of ping.exe, which waits about 20 s
        let ping = PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| "C:/Windows".into())).join("System32").join("PING.EXE");
        fs::copy(&ping, root.join("betterspice.exe")).unwrap();
        let mut child = std::process::Command::new(root.join("betterspice.exe")).args(["-n", "20", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(fs::remove_file(root.join("betterspice.exe")).is_err(), "a running exe cannot be deleted (the case under test)");
        let ops = vec![
            Op { path: "betterspice.exe".into(), old: "0".into(), had_old: true, replace: true },
            Op { path: "examples/deep/added.bsc".into(), old: "1".into(), had_old: false, replace: true },
        ];
        write_journal(&work, &Journal { state: "applying".into(), version: "0.2.1".into(), from: "0.2.0".into(), ops }).unwrap();
        let r = recover(&f.install);
        let back = get(&f.install, "betterspice.exe");
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(r.not_put_back, None, "every file is back");
        assert_eq!(r.rolled_back.as_deref(), Some("0.2.1"));
        assert!(r.start_again, "the running exe was put back: the old version runs from the next start");
        assert_eq!(back, "old exe", "the old exe is back in place");
        // the new exe waited in the working folder while it ran; the next start clears it away
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert_eq!(recover(&f.install), Recovered::default());
        assert_original(&f.install);
    }

    /// A file that can neither be deleted nor renamed (held with no sharing): nothing is thrown away, the next start retries.
    #[cfg(windows)]
    #[test]
    fn a_file_that_cannot_be_put_back_keeps_the_journal_for_the_next_start() {
        use std::os::windows::fs::OpenOptionsExt;
        let f = fixture(None);
        let root = long_path(&f.install).unwrap();
        let work = root.join(WORK_DIR);
        fs::create_dir_all(work.join("old")).unwrap();
        fs::rename(root.join("betterspice.exe"), work.join("old/0")).unwrap();
        fs::write(root.join("betterspice.exe"), "new exe").unwrap();
        let ops = vec![Op { path: "betterspice.exe".into(), old: "0".into(), had_old: true, replace: true }];
        write_journal(&work, &Journal { state: "applying".into(), version: "0.2.1".into(), from: "0.2.0".into(), ops }).unwrap();
        let lock = fs::OpenOptions::new().read(true).share_mode(0).open(root.join("betterspice.exe")).unwrap();
        let r = recover(&f.install);
        assert_eq!(r.rolled_back, None, "not said to be put back");
        let n = r.not_put_back.expect("said not to be put back");
        assert_eq!((n.version.as_str(), n.from.as_str(), n.files.len()), ("0.2.1", "0.2.0", 1), "{n:?}");
        assert!(work.join("old/0").exists() && work.join(JOURNAL).exists(), "the old exe and the journal are kept");
        drop(lock);
        let r2 = recover(&f.install);
        assert_eq!(r2.rolled_back.as_deref(), Some("0.2.1"), "the next start puts it back");
        assert_eq!(get(&f.install, "betterspice.exe"), "old exe");
        assert!(!work.exists());
    }

    #[cfg(windows)]
    #[test]
    fn a_locked_file_puts_everything_back() {
        use std::os::windows::fs::OpenOptionsExt;
        let f = fixture(None);
        // no sharing at all, the way a viewer can hold a file: it can't be renamed
        let lock = fs::OpenOptions::new().read(true).share_mode(0).open(f.install.join("examples/gone.bsc")).unwrap();
        let e = apply(&f.patch, &f.install, "0.2.0", &f.public, |_, _| {}).unwrap_err();
        drop(lock);
        assert!(e.contains("put back"), "{e}");
        assert_original(&f.install);
    }

    #[cfg(windows)]
    #[test]
    fn deeper_than_260_characters() {
        let t = Tmp::new("deep");
        let (base, new, install) = (t.0.join("b"), t.0.join("n"), t.0.join("i"));
        fs::create_dir_all(&base).unwrap();
        fs::create_dir_all(&install).unwrap();
        let rel = format!("examples/{}/x.bsc", std::iter::repeat("d".repeat(60)).take(6).collect::<Vec<_>>().join("/"));
        let long = long_path(&new).unwrap().join(rel.replace('/', "\\"));
        fs::create_dir_all(long.parent().unwrap()).unwrap();
        fs::write(&long, "deep").unwrap();
        let (private, public) = sign::generate().unwrap();
        let patch = t.0.join("p.bspatch");
        make(&base, &new, &meta(), &private, None, &patch).unwrap();
        apply(&patch, &install, "0.2.0", &public, |_, _| {}).unwrap();
        assert_eq!(fs::read_to_string(long_path(&install).unwrap().join(rel.replace('/', "\\"))).unwrap(), "deep");
    }

    /// A new zip around a signed list: the same manifest and signature, the `files/` members given here.
    fn zip_with(manifest: &[u8], signature: &[u8], files: &[(String, Vec<u8>)], out: &Path) {
        let mut w = zip::ZipWriter::new(fs::File::create(out).unwrap());
        let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        w.start_file(MANIFEST, o).unwrap();
        w.write_all(manifest).unwrap();
        w.start_file(SIGNATURE, o).unwrap();
        w.write_all(signature).unwrap();
        for (rel, b) in files {
            w.start_file(format!("{FILES}{rel}"), o).unwrap();
            w.write_all(b).unwrap();
        }
        w.finish().unwrap();
    }

    fn members(path: &Path) -> (Vec<u8>, Vec<u8>, Vec<(String, Vec<u8>)>) {
        let mut z = zip::ZipArchive::new(fs::File::open(path).unwrap()).unwrap();
        let mut m = vec![];
        z.by_name(MANIFEST).unwrap().read_to_end(&mut m).unwrap();
        let mut s = vec![];
        z.by_name(SIGNATURE).unwrap().read_to_end(&mut s).unwrap();
        let mut files = vec![];
        for i in 0..z.len() {
            let mut e = z.by_index(i).unwrap();
            let name = e.name().unwrap().into_owned();
            if let Some(rel) = name.strip_prefix(FILES).map(String::from) {
                let mut b = vec![];
                e.read_to_end(&mut b).unwrap();
                files.push((rel, b));
            }
        }
        (m, s, files)
    }

    /// A patch signed by any key is still refused when its list is for another program or in a newer format.
    #[test]
    fn a_signed_patch_for_another_app_or_format_is_refused() {
        let t = Tmp::new("foreign");
        let (base, new) = (t.0.join("b"), t.0.join("n"));
        put(&base, "betterspice.exe", "old exe");
        put(&new, "betterspice.exe", "new exe");
        let (private, public) = sign::generate().unwrap();
        let good = t.0.join("good.bspatch");
        let m = make(&base, &new, &meta(), &private, None, &good).unwrap();
        let (_, _, files) = members(&good);
        for what in ["app", "format"] {
            let mut m2 = m.clone();
            if what == "app" {
                m2.app = "another-program".into();
            } else {
                m2.format = 2;
            }
            let text = serde_json::to_vec(&m2).unwrap();
            let sig = sign::sign(&text, &private).unwrap();
            let f = t.0.join(format!("{what}.bspatch"));
            zip_with(&text, sig.as_bytes(), &files, &f);
            let e = read(&f, &public).unwrap_err();
            if what == "app" {
                assert!(e.contains("another program"), "{e}");
            } else {
                assert!(e.contains("newer format"), "{e}");
            }
        }
    }

    /// A member of the zip that does not hash to what the signed list states is refused while unpacking, before any
    /// file in the install changes.
    #[test]
    fn a_file_that_does_not_match_the_signed_list_is_refused() {
        let t = Tmp::new("swapped");
        let (base, new, install) = (t.0.join("b"), t.0.join("n"), t.0.join("i"));
        for (root, text) in [(&base, "old exe"), (&new, "new exe")] {
            put(root, "betterspice.exe", text);
            put(root, "examples/a.bsc", "same");
        }
        put(&base, "examples/gone.bsc", "bye");
        put(&install, "betterspice.exe", "old exe");
        put(&install, "examples/a.bsc", "same");
        put(&install, "examples/gone.bsc", "bye");
        let (private, public) = sign::generate().unwrap();
        let good = t.0.join("good.bspatch");
        make(&base, &new, &meta(), &private, None, &good).unwrap();
        let (m, s, mut files) = members(&good);
        // the same length, other bytes: the zip is intact, only the signed list knows the right content
        for (rel, b) in files.iter_mut() {
            if rel == "betterspice.exe" {
                *b = b"old exe".to_vec();
            }
        }
        let bad = t.0.join("bad.bspatch");
        zip_with(&m, &s, &files, &bad);
        let e = apply(&bad, &install, "0.2.0", &public, |_, _| {}).unwrap_err();
        assert!(e.contains("don't match the signed list"), "{e}");
        assert_eq!(get(&install, "betterspice.exe"), "old exe", "the install changed");
    }

    /// The signature member is capped like the list: an oversized one is refused by its size, before it is read (and
    /// before its signature could be called wrong).
    #[test]
    fn a_signature_member_over_the_size_cap_is_refused_before_it_is_read() {
        let t = Tmp::new("big-sig");
        let f = t.0.join("big.bspatch");
        let mut w = zip::ZipWriter::new(fs::File::create(&f).unwrap());
        let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        w.start_file(MANIFEST, o).unwrap();
        w.write_all(br#"{"format":1}"#).unwrap();
        w.start_file(SIGNATURE, o).unwrap();
        w.write_all(&vec![b'0'; (MAX_SIGNATURE + 1) as usize]).unwrap();
        w.finish().unwrap();
        let e = read(&f, "00").unwrap_err();
        assert!(e.contains(SIGNATURE) && e.contains("larger"), "{e}");
        assert!(!e.contains("signature does not match"), "the oversized signature was read first: {e}");
    }
}
