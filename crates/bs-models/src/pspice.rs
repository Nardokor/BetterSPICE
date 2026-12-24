//! Cadence-encrypted (CDNENC) vendor models through the owner's licensed PSpice (desktop only).
//!
//! BetterSPICE never decrypts or reads an encrypted block: the parser replaces each block by one marker card. A circuit
//! that uses such a model is exported as a PSpice netlist that `.LIB`s the vendor's original file, and `pspice.exe`
//! (which decrypts its own models internally, as it is meant to) runs the whole circuit. One engine per run: when any
//! part needs PSpice, every analysis of that circuit runs in PSpice, never split across simulators.
//!
//! Batch mode (found by experiment with PSpice 23.1, PSpice for TI): `pspice.exe -r <file.cir>` simulates and writes
//! `<file>.out` (listing, errors, warnings) and, for `.PROBE/CSDF <vars>`, `<file>.csd` (text "Common Simulation Data
//! Format", 8 digits with `.OPTIONS NUMDGT=8`). It does not exit afterwards (the GUI stays open), so the run is over
//! when the `.out` shows the final circuit's "Total job time"; the process is then stopped. A file may hold several
//! circuits, each ended by `.END` (one title line each); PSpice runs them one after the other, an error in one does
//! not stop the next, and each gets its own `#H` section in the `.csd`. Node voltages are written `V([node])` (a bare
//! `V(out)` is taken as the voltage across a device named `out`). The process runs invisible ([`crate::pspice_proc`]).
//!
//! PSpice is found at `BSPICE_PSPICE` (the exe or its install folder), the registry's App Paths entry, then
//! `C:\Cadence\PSpiceTI\tools\bin\pspice.exe` and `C:\Cadence\*\tools\bin\pspice.exe`.
//!
//! Linux: BetterSPICE itself is native; only `pspice.exe` runs under Wine, and only for Cadence-encrypted models.
//! Wine is `BSPICE_WINE` or `wine` / `wine64` on PATH; PSpice is `BSPICE_PSPICE` (the exe inside a Wine prefix) or
//! `<prefix>/drive_c/Cadence/PSpiceTI/tools/bin/pspice.exe` with `<prefix>` = `$WINEPREFIX` or `~/.wine`. The run is
//! the same batch mode (`wine pspice.exe -r bspice.cir`); paths in the deck are written on Wine's `Z:` drive.
//! Without Wine and PSpice nothing else changes: those parts fall back to their fitted behavioural models.

use crate::bench::{Ana, Bench, El, Src};
use crate::catalog::default_search_dirs;
use crate::ng::Plot;
use crate::parse::{DefRef, Library};
use crate::text::fmt_num;
use bs_engine::{Circuit, Diag};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

// ---------------------------------------------------------------- finding PSpice

/// Wine for running `pspice.exe` on Linux / macOS: `BSPICE_WINE` (a file), else `wine`, then `wine64` on PATH.
/// Always None on Windows.
pub fn find_wine() -> Option<PathBuf> {
    if cfg!(windows) {
        return None;
    }
    if let Some(w) = std::env::var_os("BSPICE_WINE").map(PathBuf::from) {
        return w.is_file().then_some(w);
    }
    let path = std::env::var_os("PATH")?;
    for name in ["wine", "wine64"] {
        if let Some(p) = std::env::split_paths(&path).map(|d| d.join(name)).find(|p| p.is_file()) {
            return Some(p);
        }
    }
    None
}

/// The Wine prefix a `pspice.exe` path lies in (`<prefix>/drive_c/...`), else `$WINEPREFIX`.
pub fn wine_prefix_of(exe: &Path) -> Option<PathBuf> {
    let s = exe.to_string_lossy();
    if let Some(i) = s.find("/drive_c/") {
        return Some(PathBuf::from(&s[..i]));
    }
    std::env::var_os("WINEPREFIX").map(PathBuf::from)
}

/// How to make PSpice available on this operating system (Diagnostics fix text, status bar tip, manual).
pub fn enable_steps() -> &'static str {
    if cfg!(windows) {
        "Install PSpice for TI (free from ti.com, needs a TI account sign-in) at its default folder C:\\Cadence\\PSpiceTI, or set BSPICE_PSPICE to pspice.exe, then run Simulate again."
    } else if cfg!(target_os = "macos") {
        "PSpice is not available on macOS: these parts always use their fitted behavioural models. For the vendor model itself, run the circuit in BetterSPICE on Windows with PSpice for TI."
    } else {
        "Linux: install Wine (sudo apt install wine), install PSpice for TI into its prefix (wine PSpice-For-TI_setup.exe, default folder C:\\Cadence\\PSpiceTI), or set BSPICE_PSPICE to that pspice.exe and BSPICE_WINE to wine. Then restart BetterSPICE. Wine runs pspice.exe only, nothing else."
    }
}

/// PSpice availability for the status bar and app_info: `{found, path, wine, via, steps}`.
pub fn status() -> serde_json::Value {
    let exe = find_pspice();
    let wine = find_wine();
    serde_json::json!({
        "found": exe.is_some(),
        "path": exe.as_ref().map(|p| p.display().to_string()),
        "wine": wine.as_ref().map(|p| p.display().to_string()),
        "via": if cfg!(windows) { "native" } else { "wine" },
        "steps": enable_steps(),
    })
}

/// `pspice.exe`: `BSPICE_PSPICE` (the exe or its folder), the App Paths registry key, then the standard install folders.
/// On Linux / macOS only when Wine is there too (the exe inside a Wine prefix).
pub fn find_pspice() -> Option<PathBuf> {
    if !cfg!(windows) && find_wine().is_none() {
        return None;
    }
    if let Some(v) = std::env::var_os("BSPICE_PSPICE") {
        let p = PathBuf::from(v);
        if p.as_os_str().is_empty() || p.as_os_str() == "0" || p.as_os_str().eq_ignore_ascii_case("off") {
            return None;
        }
        if p.is_file() {
            return Some(p);
        }
        return [p.join("pspice.exe"), p.join("tools").join("bin").join("pspice.exe")].into_iter().find(|q| q.is_file());
    }
    static FOUND: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    FOUND
        .get_or_init(|| {
            let mut cands: Vec<PathBuf> = vec![];
            if let Some(p) = registry_app_path() {
                cands.push(p);
            }
            #[cfg(windows)]
            let roots: Vec<PathBuf> = {
                cands.push(PathBuf::from(r"C:\Cadence\PSpiceTI\tools\bin\pspice.exe"));
                [r"C:\Cadence", r"C:\Program Files\Cadence", r"C:\OrCAD"].iter().map(PathBuf::from).collect()
            };
            // Wine: the same folders inside the prefix ($WINEPREFIX, else ~/.wine)
            #[cfg(not(windows))]
            let roots: Vec<PathBuf> = {
                let prefix = std::env::var_os("WINEPREFIX").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".wine")));
                match prefix.map(|p| p.join("drive_c")) {
                    Some(c) => {
                        cands.push(c.join("Cadence").join("PSpiceTI").join("tools").join("bin").join("pspice.exe"));
                        vec![c.join("Cadence"), c.join("Program Files").join("Cadence"), c.join("OrCAD")]
                    }
                    None => vec![],
                }
            };
            for root in roots {
                if let Ok(rd) = std::fs::read_dir(root) {
                    let mut v: Vec<PathBuf> = rd.filter_map(|e| e.ok()).map(|e| e.path().join("tools").join("bin").join("pspice.exe")).collect();
                    v.sort();
                    cands.extend(v);
                }
            }
            cands.into_iter().find(|p| p.is_file())
        })
        .clone()
}

/// `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\pspice.exe` (set by Cadence installers), via reg.exe.
fn registry_app_path() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let out = std::process::Command::new("reg")
            .args(["query", r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\pspice.exe", "/ve"])
            .creation_flags(0x0800_0000)
            .output()
            .ok()?;
        let s = String::from_utf8_lossy(&out.stdout);
        let line = s.lines().find(|l| l.contains("REG_SZ"))?;
        let p = PathBuf::from(line.split("REG_SZ").nth(1)?.trim().trim_matches('"'));
        return p.is_file().then_some(p);
    }
    #[allow(unreachable_code)]
    None
}

/// Traces PSpice may save per run: PSpice for TI (its install folder `PSpiceTI`) allows at most 4 when the circuit
/// uses imported models (ORPSIM-16583); `BSPICE_PSPICE_TRACES` overrides.
pub fn trace_limit() -> usize {
    if let Some(n) = std::env::var("BSPICE_PSPICE_TRACES").ok().and_then(|s| s.parse().ok()) {
        return n;
    }
    match find_pspice() {
        Some(p) if p.display().to_string().to_ascii_lowercase().contains("pspiceti") => 4,
        _ => usize::MAX,
    }
}

/// "PSpice is not installed" text for Diags and validation reasons.
pub fn missing_text() -> String {
    if cfg!(windows) {
        "PSpice was not found (set BSPICE_PSPICE to pspice.exe, or install PSpice for TI at C:\\Cadence\\PSpiceTI)".to_string()
    } else if cfg!(target_os = "macos") {
        "PSpice is not available on macOS".to_string()
    } else if find_wine().is_none() {
        "PSpice was not found: on Linux it runs under Wine, and Wine is not installed (install wine, then PSpice for TI into its prefix, or set BSPICE_WINE / BSPICE_PSPICE)".to_string()
    } else {
        "PSpice was not found in the Wine prefix (install PSpice for TI with wine at C:\\Cadence\\PSpiceTI, or set BSPICE_PSPICE to its pspice.exe)".to_string()
    }
}

// ---------------------------------------------------------------- progress / cancel (the app's simulate_progress / simulate_cancel)

static ACTIVE: AtomicBool = AtomicBool::new(false);
static CANCEL: AtomicBool = AtomicBool::new(false);
static PERCENT_BITS: AtomicU64 = AtomicU64::new(u64::MAX);
static STARTED: Mutex<Option<Instant>> = Mutex::new(None);
/// One interactive (Simulate) run at a time; validation batches do not use this gate.
static ONE: Mutex<()> = Mutex::new(());

/// `(percent if known, elapsed ms)` of the Simulate run in flight, None when idle.
pub fn progress() -> Option<(Option<f64>, u64)> {
    if !ACTIVE.load(Ordering::SeqCst) {
        return None;
    }
    let b = PERCENT_BITS.load(Ordering::SeqCst);
    let p = if b == u64::MAX { None } else { Some(f64::from_bits(b)) };
    let ms = STARTED.lock().ok().and_then(|s| *s).map(|t| t.elapsed().as_millis() as u64).unwrap_or(0);
    Some((p, ms))
}

/// Stop the Simulate run in flight (its process is killed). False when nothing runs.
pub fn cancel() -> bool {
    if ACTIVE.load(Ordering::SeqCst) {
        CANCEL.store(true, Ordering::SeqCst);
        true
    } else {
        false
    }
}

// ---------------------------------------------------------------- running a file of circuits

/// One circuit of a batch: lines without the title and `.END`.
#[derive(Clone, Debug, Default)]
pub struct Circ {
    pub lines: Vec<String>,
    /// Circuits of one group (one catalog entry's benches): after one of them times out, the rest of the group is
    /// skipped (a model that is too slow for one bench is too slow for its others).
    pub group: Option<usize>,
}

/// Result of one circuit.
#[derive(Clone, Debug, Default)]
pub struct CircOut {
    /// `ERROR(...)` messages (with the netlist line PSpice quotes before them, when it does).
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    /// `.csd` sections of this circuit (one per analysis).
    pub data: Vec<Csd>,
    /// The circuit did not finish (timeout or cancel).
    pub unfinished: bool,
    /// The circuit's part of the `.out` listing.
    pub out: String,
}

/// One CSDF analysis section.
#[derive(Clone, Debug, Default)]
pub struct Csd {
    pub title: String,
    pub analysis: String,
    pub complex: bool,
    pub names: Vec<String>,
    pub x: Vec<f64>,
    /// `rows[k][j]` = value of `names[j]` at `x[k]` (real part).
    pub re: Vec<Vec<f64>>,
    pub im: Vec<Vec<f64>>,
}

/// A fresh scratch folder for one batch of circuits; dropping it deletes the folder and its files.
fn work_dir() -> std::io::Result<tempfile::TempDir> {
    tempfile::Builder::new().prefix("bspice-pspice-").tempdir()
}

/// Delete a batch's work folder (kept when `BSPICE_PSPICE_KEEP` is set, for debugging).
fn remove_work_dir(dir: tempfile::TempDir) {
    if std::env::var_os("BSPICE_PSPICE_KEEP").is_some() {
        let _kept = dir.keep();
    }
}

const TAG: &str = "BSPC";

/// Parse a `.csd` file into sections.
pub fn parse_csd(text: &str) -> Vec<Csd> {
    let mut out: Vec<Csd> = vec![];
    let mut cur: Option<Csd> = None;
    let mut mode = 0u8; // 1 header, 2 names, 3 data
    let mut row_re: Vec<f64> = vec![];
    let mut row_im: Vec<f64> = vec![];
    let flush_row = |c: &mut Csd, re: &mut Vec<f64>, im: &mut Vec<f64>| {
        if !re.is_empty() || !c.names.is_empty() && c.x.len() > c.re.len() {
            let n = c.names.len();
            re.resize(n, f64::NAN);
            im.resize(n, 0.0);
            c.re.push(std::mem::take(re));
            c.im.push(std::mem::take(im));
        }
    };
    let hval = |l: &str, k: &str| -> Option<String> {
        // whole keys only (SUBTITLE= contains TITLE=)
        let pat = format!("{k}='");
        let p = l.match_indices(&pat).map(|(i, _)| i).find(|&i| i == 0 || l.as_bytes()[i - 1] == b' ')?;
        let rest = &l[p + k.len() + 2..];
        Some(rest[..rest.find('\'')?].to_string())
    };
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with("#H") {
            if let Some(mut c) = cur.take() {
                flush_row(&mut c, &mut row_re, &mut row_im);
                out.push(c);
            }
            cur = Some(Csd::default());
            mode = 1;
            continue;
        }
        let Some(c) = cur.as_mut() else { continue };
        if l.starts_with("#N") {
            mode = 2;
            continue;
        }
        if l.starts_with("#;") {
            flush_row(c, &mut row_re, &mut row_im);
            mode = 0;
            continue;
        }
        if let Some(rest) = l.strip_prefix("#C") {
            flush_row(c, &mut row_re, &mut row_im);
            mode = 3;
            if let Some(x) = rest.split_whitespace().next().and_then(|s| s.parse::<f64>().ok()) {
                c.x.push(x);
            }
            continue;
        }
        match mode {
            1 => {
                if let Some(t) = hval(l, "TITLE") {
                    c.title = t;
                }
                if let Some(a) = hval(l, "ANALYSIS") {
                    c.analysis = a;
                }
                if let Some(cv) = hval(l, "COMPLEXVALUES") {
                    c.complex = cv.eq_ignore_ascii_case("yes");
                }
            }
            2 => {
                let mut s = l;
                while let Some(a) = s.find('\'') {
                    let rest = &s[a + 1..];
                    let Some(b) = rest.find('\'') else { break };
                    c.names.push(rest[..b].to_string());
                    s = &rest[b + 1..];
                }
            }
            3 => {
                for tok in l.split_whitespace() {
                    let (val, idx) = tok.rsplit_once(':').unwrap_or((tok, ""));
                    let k: usize = idx.parse::<usize>().unwrap_or(row_re.len() + 1).max(1) - 1;
                    let (re, im) = match val.split_once('/') {
                        Some((a, b)) => (a.parse().unwrap_or(f64::NAN), b.parse().unwrap_or(0.0)),
                        None => (val.parse().unwrap_or(f64::NAN), 0.0),
                    };
                    if row_re.len() <= k {
                        row_re.resize(k + 1, f64::NAN);
                        row_im.resize(k + 1, 0.0);
                    }
                    row_re[k] = re;
                    row_im[k] = im;
                }
            }
            _ => {}
        }
    }
    if let Some(mut c) = cur.take() {
        flush_row(&mut c, &mut row_re, &mut row_im);
        out.push(c);
    }
    out
}

/// Split a `.out` listing into the parts of each tagged circuit (`* BSPC<k> ...` titles): `k -> text`.
fn split_out(out: &str) -> BTreeMap<usize, String> {
    let mut m: BTreeMap<usize, String> = BTreeMap::new();
    let mut cur: Option<usize> = None;
    let mut pending_header: Vec<&str> = vec![];
    for line in out.lines() {
        let t = line.trim();
        if t.starts_with("****") && t.contains("PSpice") {
            pending_header.push(line);
            continue;
        }
        // the title in a page header is " * BSPC<k>" (the circuit echo has no leading blank)
        if let Some(rest) = line.strip_prefix(" * ").and_then(|r| r.strip_prefix(TAG)) {
            let k: Option<usize> = rest.split(|c: char| !c.is_ascii_digit()).next().and_then(|s| s.parse().ok());
            if let Some(k) = k {
                cur = Some(k);
                pending_header.clear();
                continue;
            }
        }
        if let Some(k) = cur {
            let e = m.entry(k).or_default();
            for h in pending_header.drain(..) {
                e.push_str(h);
                e.push('\n');
            }
            e.push_str(line);
            e.push('\n');
        }
    }
    m
}

/// Errors / warnings of one circuit's listing; an error gets the netlist line PSpice echoed above it.
fn messages(text: &str) -> (Vec<String>, Vec<String>) {
    let mut errs = vec![];
    let mut warns = vec![];
    let lines: Vec<&str> = text.lines().collect();
    for (i, l) in lines.iter().enumerate() {
        let t = l.trim();
        let low = t.to_ascii_lowercase();
        if low.starts_with("error(") || low.starts_with("error -") || low.starts_with("error:") {
            // "R1 1 2 x\n------$\nERROR(ORPSIM-...): msg": the echoed card two lines up
            let mut ctx = String::new();
            if i >= 2 && lines[i - 1].trim().starts_with("---") {
                ctx = lines[i - 2].trim().to_string();
            }
            let mut msg = t.to_string();
            // continuation lines of the message (indented, non-empty)
            let mut j = i + 1;
            while low.starts_with("error(") && j < lines.len() && !lines[j].trim().is_empty() && lines[j].starts_with(' ') && !lines[j].trim().starts_with("ERROR") && j < i + 4 {
                msg.push(' ');
                msg.push_str(lines[j].trim());
                j += 1;
            }
            errs.push(if ctx.is_empty() { msg } else { format!("{msg} (at: {ctx})") });
        } else if low.starts_with("warning(") || low.starts_with("warning -") {
            if !warns.iter().any(|w: &String| w == t) {
                warns.push(t.to_string());
            }
        }
    }
    (errs, warns)
}

fn cancel_flag(interactive: bool) -> bool {
    interactive && (CANCEL.load(Ordering::SeqCst) || bs_ngspice::job_cancelled())
}

/// Run circuits through PSpice, invisibly: one process for the whole batch (a circuit that hangs is reported as
/// unfinished, and the rest runs again in a new process). `per_circ` is the time allowed per circuit.
pub fn run_batch(circs: &[Circ], per_circ: Duration, interactive: bool) -> Result<Vec<CircOut>, String> {
    let exe = find_pspice().ok_or_else(missing_text)?;
    let mut results: Vec<Option<CircOut>> = vec![None; circs.len()];
    let mut pending: Vec<usize> = (0..circs.len()).collect();
    let mut retried: BTreeSet<usize> = BTreeSet::new();
    let mut rounds = 0;
    let mut slow_groups: BTreeSet<usize> = BTreeSet::new();
    while !pending.is_empty() {
        rounds += 1;
        if rounds > circs.len() + 2 {
            break;
        }
        let mut todo: Vec<usize> = vec![];
        for &k in &pending {
            match circs[k].group {
                Some(g) if slow_groups.contains(&g) => {
                    results[k] = Some(CircOut { unfinished: true, errors: vec!["skipped: another bench of this model did not finish in time".into()], ..Default::default() });
                }
                _ => todo.push(k),
            }
        }
        if todo.is_empty() {
            break;
        }
        let start0 = todo[0];
        let dir = match work_dir() {
            Ok(d) => d,
            Err(e) => return Err(format!("cannot make a scratch folder for PSpice: {e}")),
        };
        let mut text = String::new();
        for &k in &todo {
            text.push_str(&format!("* {TAG}{k}\n"));
            for l in &circs[k].lines {
                text.push_str(l);
                text.push('\n');
            }
            text.push_str(".END\n");
        }
        // a last tiny circuit: its "Total job time" says that every circuit before it finished
        text.push_str(&format!("* {TAG}{} end\nV_BSEND BSEND 0 1\nR_BSEND BSEND 0 1\n.OP\n.END\n", circs.len()));
        let cir = dir.path().join("bspice.cir");
        if let Err(e) = std::fs::write(&cir, &text) {
            remove_work_dir(dir);
            return Err(format!("cannot write {}: {e}", cir.display()));
        }
        let out_path = dir.path().join("bspice.out");
        let csd_path = dir.path().join("bspice.csd");
        let end_tag = format!("\n * {TAG}{} end", circs.len());
        let mut last_read = Instant::now() - Duration::from_secs(1);
        let mut last_len = 0u64;
        let mut last_change = Instant::now();
        let mut current_started = Instant::now();
        let mut current_k = start0;
        let stop_k = std::sync::atomic::AtomicUsize::new(usize::MAX);
        let error_stop = AtomicBool::new(false);
        let busy = AtomicBool::new(false);
        let pid_seen = std::cell::Cell::new(0u32);
        let mut done = || {
            if last_read.elapsed() < Duration::from_millis(200) {
                return false;
            }
            last_read = Instant::now();
            let len = std::fs::metadata(&out_path).map(|m| m.len()).unwrap_or(0) + std::fs::metadata(&csd_path).map(|m| m.len()).unwrap_or(0);
            if len != last_len {
                last_len = len;
                last_change = Instant::now();
            }
            // lossy: a listing can hold Latin-1 text from a vendor file (read_to_string would fail on it forever)
            // no listing yet: PSpice is still reading the first circuit (or stuck before it); the circuit timeout
            // still applies
            let raw = std::fs::read(&out_path).unwrap_or_default();
            // PSpice's simulation manager still lists the previous (stopped) run of this series and asks whether to
            // stop it: our own stale run, so "Stop the simulation and run the new one" (never "use as default", which
            // would change the user's PSpice settings)
            #[cfg(windows)]
            if raw.is_empty() && pid_seen.get() != 0 && !interactive && crate::pspice_proc::KEEP_HELPERS.load(Ordering::SeqCst) {
                for d in crate::pspice_proc::dialogs(pid_seen.get()) {
                    if d.2.iter().any(|x| x.2.contains("A simulation is currently running")) {
                        crate::pspice_proc::press(&d, &["Stop the simulation and run the new one"]);
                        crate::pspice_proc::press(&d, &["OK"]);
                    }
                }
            }
            // Simulate while another PSpice simulation runs (the user's own): never stop theirs; say PSpice is busy
            #[cfg(windows)]
            if raw.is_empty() && pid_seen.get() != 0 && interactive && last_read.duration_since(current_started) > Duration::from_secs(2) {
                if crate::pspice_proc::dialogs(pid_seen.get()).iter().any(|d| d.2.iter().any(|x| x.2.contains("A simulation is currently running"))) {
                    busy.store(true, Ordering::SeqCst);
                    return true;
                }
            }
            if raw.is_empty() && current_started.elapsed() > per_circ {
                if std::env::var_os("BSPICE_PSPICE_DEBUG").is_some() {
                    #[cfg(windows)]
                    for d in crate::pspice_proc::dialogs(pid_seen.get()) {
                        eprintln!("pspice: no listing after {:.0} s; dialog {:?}: {:?}", per_circ.as_secs_f64(), d.1, d.2.iter().map(|x| &x.2).filter(|t| !t.is_empty()).collect::<Vec<_>>());
                    }
                }
                stop_k.store(current_k, Ordering::SeqCst);
                return true;
            }
            let s = String::from_utf8_lossy(&raw).into_owned();
            if let Some(p) = s.rfind(&end_tag) {
                // finished; stop once the files have not grown for a moment (the .csd is flushed last)
                if (s[p..].contains("Total job time") || s[p..].contains("JOB CONCLUDED")) && last_change.elapsed() > Duration::from_millis(400) {
                    return true;
                }
            }
            // which circuit runs now: the last tag in the listing
            let k = s.rfind(&format!("\n * {TAG}")).and_then(|p| s[p + 4 + TAG.len()..].split(|c: char| !c.is_ascii_digit()).next().and_then(|x| x.parse::<usize>().ok())).unwrap_or(start0);
            if k != current_k {
                current_k = k;
                current_started = Instant::now();
            }
            if interactive {
                // progress: the last time / frequency point in the .csd against the analysis end
                if let Ok(csd) = std::fs::read(&csd_path) {
                    let head = String::from_utf8_lossy(&csd[..csd.len().min(2000)]).to_string();
                    let xb = head.find("XBEGIN='").and_then(|p| head[p + 8..].split('\'').next()?.parse::<f64>().ok());
                    let xe = head.rfind("XEND='").and_then(|p| head[p + 6..].split('\'').next()?.parse::<f64>().ok());
                    let tail = String::from_utf8_lossy(&csd[csd.len().saturating_sub(4000)..]).to_string();
                    let xl = tail.rfind("#C ").and_then(|p| tail[p + 3..].split_whitespace().next()?.parse::<f64>().ok());
                    if let (Some(b), Some(e), Some(x)) = (xb, xe, xl) {
                        let frac = if head.contains("SWEEPMODE='LOG'") && b > 0.0 && e > b && x > 0.0 { (x / b).ln() / (e / b).ln() } else if e != b { (x - b) / (e - b) } else { 0.0 };
                        PERCENT_BITS.store((frac.clamp(0.0, 1.0) * 100.0).to_bits(), Ordering::SeqCst);
                    }
                }
            }
            // an analysis error (convergence) makes batch PSpice wait for the user: the circuit is over, stop the
            // process, the rest runs again
            let cur_text = s.rfind(&format!("\n * {TAG}{current_k}")).map(|p| &s[p..]).unwrap_or("");
            // (the listing is buffered while PSpice waits, so the dialog itself is the surer sign)
            #[cfg(windows)]
            let paused = last_change.elapsed() > Duration::from_secs(2) && pid_seen.get() != 0 && crate::pspice_proc::dialogs(pid_seen.get()).iter().any(|d| d.1.contains("Runtime Settings") || d.2.iter().any(|x| x.2.contains("currently paused")));
            #[cfg(not(windows))]
            let paused = false;
            if (cur_text.contains("ERROR --") && last_change.elapsed() > Duration::from_millis(700)) || paused {
                error_stop.store(true, Ordering::SeqCst);
                stop_k.store(current_k, Ordering::SeqCst);
                return true;
            }
            // a circuit that takes too long: stop the process, the rest runs again
            if current_started.elapsed() > per_circ || (!interactive && last_change.elapsed() > per_circ.min(Duration::from_secs(120)).max(Duration::from_secs(20)) && len > 0) {
                stop_k.store(current_k, Ordering::SeqCst);
                return true;
            }
            false
        };
        let total = per_circ * (todo.len() as u32 + 1) + Duration::from_secs(60);
        let ended = match crate::pspice_proc::run_hidden(&exe, &["-r", "bspice.cir"], dir.path(), total, &|| cancel_flag(interactive), &mut done, &mut |p| pid_seen.set(p)) {
            Ok(ended) => ended,
            Err(e) => {
                // PSpice never started: the work folder would stay in the temp folder for good
                remove_work_dir(dir);
                return Err(format!("cannot start PSpice ({}): {e}", exe.display()));
            }
        };
        let out = std::fs::read(&out_path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        // PSpice runs one simulation at a time per Windows session: a second pspice.exe hands its file to the PSpice
        // already running (the user's own window, or another BetterSPICE run) and exits at once without a listing
        if busy.load(Ordering::SeqCst) || matches!(ended, crate::pspice_proc::Ended::Exited(_)) && out.trim().is_empty() {
            remove_work_dir(dir);
            return Err("PSpice is busy: another PSpice simulation is running in this Windows session (a PSpice window, or another BetterSPICE run). Close it or wait for it, then run again".into());
        }
        let csd = std::fs::read(&csd_path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        let parts = split_out(&out);
        let mut sections: BTreeMap<usize, Vec<Csd>> = BTreeMap::new();
        for s in parse_csd(&csd) {
            let k = s.title.trim_start_matches('*').trim().strip_prefix(TAG).and_then(|r| r.split(|c: char| !c.is_ascii_digit()).next()?.parse::<usize>().ok());
            if let Some(k) = k {
                sections.entry(k).or_default().push(s);
            }
        }
        let stopped = stop_k.load(Ordering::SeqCst);
        // stopped mid-simulation (error, timeout, cancel): the simulation manager must forget that run
        #[cfg(windows)]
        if stopped != usize::MAX || !matches!(ended, crate::pspice_proc::Ended::Done | crate::pspice_proc::Ended::Exited(_)) {
            crate::pspice_proc::reset_helpers(&exe);
        }
        let cancelled = matches!(ended, crate::pspice_proc::Ended::Cancelled);
        let timed_out = matches!(ended, crate::pspice_proc::Ended::Timeout) || (stopped != usize::MAX && !error_stop.load(Ordering::SeqCst));
        let forced = stopped != usize::MAX || matches!(ended, crate::pspice_proc::Ended::Timeout);
        let mut next_start = circs.len();
        let mut progressed = false;
        for &k in &todo {
            let text = parts.get(&k).cloned().unwrap_or_default();
            let finished = text.contains("JOB CONCLUDED") || text.contains("Total job time") || text.contains("ERROR(") || text.contains("ERROR --") || text.contains("JOB ABORTED")
                // errors stop a circuit before its statistics; it is finished once the next circuit started
                || parts.keys().any(|&j| j > k);
            if !finished {
                if cancelled {
                    results[k] = Some(CircOut { unfinished: true, errors: vec!["Simulation cancelled.".into()], ..Default::default() });
                    continue;
                }
                if error_stop.load(Ordering::SeqCst) && k == stopped {
                    // paused on a convergence problem before the listing said so
                    results[k] = Some(CircOut { errors: vec!["ERROR -- Convergence problem (PSpice paused the simulation in its Runtime Settings dialog)".into()], out: text, ..Default::default() });
                    progressed = true;
                    continue;
                }
                if timed_out && next_start == circs.len() {
                    // the circuit that was running: unfinished; the rest of the batch runs again
                    results[k] = Some(CircOut { unfinished: true, errors: vec![format!("PSpice did not finish this circuit within {:.0} s.", per_circ.as_secs_f64())], out: text, ..Default::default() });
                    if let Some(g) = circs[k].group {
                        slow_groups.insert(g);
                    }
                    progressed = true;
                    next_start = k + 1;
                    continue;
                }
                if next_start == circs.len() {
                    next_start = k;
                }
                continue;
            }
            let (errors, warnings) = messages(&text);
            let data = sections.remove(&k).unwrap_or_default();
            // a circuit that ran clean but whose waveform section is missing: PSpice had not flushed the .csd when the
            // process was stopped for a later circuit; it runs again once
            if forced && errors.is_empty() && data.is_empty() && !retried.contains(&k) && text.contains("JOB CONCLUDED") {
                retried.insert(k);
                continue;
            }
            progressed = true;
            results[k] = Some(CircOut { errors, warnings, data, unfinished: false, out: text });
        }
        remove_work_dir(dir);
        if cancelled {
            break;
        }
        let _ = next_start;
        if !progressed && results[start0].is_none() {
            // nothing progressed: mark the first one as failed to avoid a loop
            results[start0] = Some(CircOut { unfinished: true, errors: vec![format!("PSpice produced no output for this circuit ({ended:?}).")], ..Default::default() });
        }
        pending = todo.into_iter().filter(|&k| results[k].is_none()).collect();
    }
    Ok(results.into_iter().map(|r| r.unwrap_or(CircOut { unfinished: true, errors: vec!["Simulation cancelled.".into()], ..Default::default() })).collect())
}

// ---------------------------------------------------------------- benches in PSpice (validation, characterisation)

fn src_text(s: &Src) -> String {
    match s {
        Src::Dc(x) => format!("DC {}", fmt_num(*x)),
        Src::Ac(x) => format!("DC {} AC 1", fmt_num(*x)),
        Src::Pulse { v1, v2, td, tr, pw, per } => format!("DC {} PULSE({} {} {} {} {} {} {})", fmt_num(*v1), fmt_num(*v1), fmt_num(*v2), fmt_num(*td), fmt_num(*tr), fmt_num(*tr), fmt_num(*pw), fmt_num(*per)),
    }
}

/// `.PROBE/CSDF` cards (continued with `+`, 8 names per line).
fn probe_cards(vars: &[String]) -> Vec<String> {
    let mut out = vec![];
    for (i, ch) in vars.chunks(8).enumerate() {
        out.push(format!("{}{}", if i == 0 { ".PROBE/CSDF " } else { "+ " }, ch.join(" ")));
    }
    out
}

/// A PSpice circuit of a class bench: `.LIB` of the vendor file, the bench, every node and source current probed.
pub fn bench_circ(b: &Bench, lib_file: &Path, prefix: char, model: &str) -> Circ {
    bench_circ_libs(b, &[lib_file.to_path_buf()], prefix, model)
}

/// [`bench_circ`] with several `.LIB` files: the model's own first, then the files of dependencies it uses but does
/// not define (found by `crate::resolve`, as the ngspice benches use them).
pub fn bench_circ_libs(b: &Bench, libs: &[PathBuf], prefix: char, model: &str) -> Circ {
    let mut l: Vec<String> = libs.iter().map(|f| format!(".LIB \"{}\"", plain(f))).collect();
    l.extend([ format!(".OPTIONS RELTOL={} ITL1=500 ITL2=200 ITL4=40 NUMDGT=8 NOBIAS ADVCONV", fmt_num(b.reltol.max(1e-6)))]);
    let mut nodes: Vec<String> = vec![];
    let mut cur: Vec<String> = vec![];
    let add = |n: &str, nodes: &mut Vec<String>| {
        if n != "0" && !nodes.iter().any(|x| x.eq_ignore_ascii_case(n)) {
            nodes.push(n.to_string());
        }
    };
    for e in &b.els {
        match e {
            El::V { name, p, n, src } => {
                l.push(format!("{name} {p} {n} {}", src_text(src)));
                add(p, &mut nodes);
                add(n, &mut nodes);
                cur.push(format!("I({name})"));
            }
            El::I { name, p, n, dc, ac } => {
                l.push(format!("{name} {p} {n} DC {}{}", fmt_num(*dc), if *ac { " AC 1" } else { "" }));
                add(p, &mut nodes);
                add(n, &mut nodes);
            }
            El::R { name, a, b: bb, r } => {
                l.push(format!("{name} {a} {bb} {}", fmt_num(*r)));
                add(a, &mut nodes);
                add(bb, &mut nodes);
            }
            El::L { name, a, b: bb, l: v } => {
                l.push(format!("{name} {a} {bb} {}", fmt_num(*v)));
                add(a, &mut nodes);
                add(bb, &mut nodes);
            }
            El::C { name, a, b: bb, c } => {
                l.push(format!("{name} {a} {bb} {}", fmt_num(*c)));
                add(a, &mut nodes);
                add(bb, &mut nodes);
            }
            El::Dut { nodes: dn } => {
                l.push(crate::bench::dut_line(prefix, dn, model));
                for n in dn {
                    add(n, &mut nodes);
                }
            }
        }
    }
    // a second element on every node: PSpice rejects a node with only one connection ("Less than 2 connections",
    // a pin the model leaves unused inside), ngspice accepts it; 1 TΩ to ground changes no bench result
    for (i, n) in nodes.iter().enumerate() {
        l.push(format!("R_BSQ{i} {n} 0 1e12"));
    }
    l.extend(analysis_cards(&b.ana));
    // the vectors the class measurements read first (crate::ic, crate::validate), then the other nodes
    let mut vars: Vec<String> = vec![];
    for want in ["v(bsout)", "v(bsk)", "i(vp)", "i(vin)", "i(vce)", "i(vbe)", "i(vds)", "i(vbs)", "i(vgs)", "i(vd)"] {
        let hit = if let Some(n) = want.strip_prefix("v(").and_then(|x| x.strip_suffix(')')) {
            nodes.iter().find(|x| x.eq_ignore_ascii_case(n)).map(|x| format!("V([{x}])"))
        } else {
            let e = &want[2..want.len() - 1];
            cur.iter().find(|x| x[2..x.len() - 1].eq_ignore_ascii_case(e)).cloned()
        };
        if let Some(h) = hit {
            vars.push(h);
        }
    }
    for n in &nodes {
        let v = format!("V([{n}])");
        if !vars.contains(&v) {
            vars.push(v);
        }
    }
    for c in cur {
        if !vars.contains(&c) {
            vars.push(c);
        }
    }
    vars.truncate(trace_limit().max(1));
    l.extend(probe_cards(&vars));
    Circ { lines: l, group: None }
}

/// A copy of a vendor library PSpice for TI will open. PSpice for TI refuses libraries under the user's AppData folders
/// ("ORPSIM-16276: library ... is not available"; found with PSpice 23.1: `%LOCALAPPDATA%\BetterSPICE\models`,
/// `%APPDATA%` fail, the same file under Documents, Public or `%TEMP%` runs), which is where the installers put the
/// model library. Such a file's folder (its sibling library files, which it may `.LIB` by relative name) is copied
/// once to `%TEMP%\bspice-pspice\libs\<hash of the folder>` and that copy is used. Other paths are returned as they are.
pub(crate) fn pspice_readable(p: &Path) -> PathBuf {
    if !cfg!(windows) {
        return p.to_path_buf();
    }
    let s = p.to_string_lossy().replace('/', "\\").to_ascii_lowercase();
    let temp = std::env::temp_dir().to_string_lossy().replace('/', "\\").to_ascii_lowercase();
    if !s.contains("\\appdata\\") || s.starts_with(temp.trim_end_matches('\\')) {
        return p.to_path_buf();
    }
    let (Some(dir), Some(name)) = (p.parent(), p.file_name()) else { return p.to_path_buf() };
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    let dest = std::env::temp_dir().join("bspice-pspice").join("libs").join(format!("{:016x}", h.finish()));
    let target = dest.join(name);
    if !target.is_file() {
        let _ = std::fs::create_dir_all(&dest);
        // the folder's library files (not sub-folders; a vendor folder of a few files, capped at 64 MB in all)
        let mut total = 0u64;
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let src = e.path();
                let len = e.metadata().map(|m| m.len()).unwrap_or(u64::MAX);
                if src.is_file() && (src == p || total + len <= 64 << 20) {
                    total = total.saturating_add(len);
                    let _ = std::fs::copy(&src, dest.join(e.file_name()));
                }
            }
        }
        if !target.is_file() && std::fs::copy(p, &target).is_err() {
            return p.to_path_buf();
        }
    }
    target
}

/// A path PSpice can open: without the `\?\` verbatim prefix of canonicalised Windows paths.
/// Under Wine (Linux / macOS) an absolute path is written on Wine's `Z:` drive (the whole file system):
/// `/home/u/x.lib` -> `Z:\home\u\x.lib`.
pub(crate) fn plain(p: &Path) -> String {
    let s = p.display().to_string();
    if !cfg!(windows) && s.starts_with('/') {
        return format!("Z:{}", s.replace('/', "\\"));
    }
    s.strip_prefix(r"\\?\").or_else(|| s.strip_prefix("//?/")).unwrap_or(&s).to_string()
}

fn analysis_cards(a: &Ana) -> Vec<String> {
    match a {
        // the operating point as a one-step DC sweep of a dummy source: the .csd gets it with 8 digits
        Ana::Op => vec!["V_BSOP BSOP 0 0".into(), ".DC V_BSOP 0 1 1".into()],
        Ana::Dc { src, start, stop, step } => vec![format!(".DC LIN {src} {} {} {}", fmt_num(*start), fmt_num(*stop), fmt_num(step.abs()))],
        Ana::Ac { f1, f2, ppd } => vec![format!(".AC DEC {ppd} {} {}", fmt_num(*f1), fmt_num(*f2))],
        Ana::Tran { step, stop } => vec![format!(".TRAN {} {} 0 {}", fmt_num(*step), fmt_num(*stop), fmt_num(*step))],
        Ana::TranUic { step, stop } => vec![format!(".TRAN {} {} 0 {} SKIPBP", fmt_num(*step), fmt_num(*stop), fmt_num(*step))],
    }
}

/// The `.csd` result of a bench as an ngspice-style [`Plot`] (lower-case `v(node)` / `i(vname)` keys), so the bench
/// measurement code is shared with the ngspice benches. `op`: the first point of the dummy sweep.
pub fn to_plot(c: &CircOut, op: bool) -> Option<Plot> {
    let s = c.data.first()?;
    if s.x.is_empty() {
        return None;
    }
    let mut p = Plot::default();
    let n = if op { 1 } else { s.x.len() };
    if !op {
        p.x = s.x.clone();
    }
    for (j, name) in s.names.iter().enumerate() {
        let key = name.replace(['[', ']'], "").to_ascii_lowercase();
        if s.complex {
            p.c.insert(key, (0..n).map(|k| (s.re[k].get(j).copied().unwrap_or(f64::NAN), s.im[k].get(j).copied().unwrap_or(0.0))).collect());
        } else {
            p.v.insert(key, (0..n).map(|k| s.re[k].get(j).copied().unwrap_or(f64::NAN)).collect());
        }
    }
    p.warnings = c.warnings.clone();
    Some(p)
}

// ---------------------------------------------------------------- which circuits need PSpice

/// The marker of an encrypted block PSpice can run (Cadence PSpice CDNENC).
pub fn is_cdnenc(marker: &str) -> bool {
    marker.to_ascii_uppercase().contains("CDNENC")
}

/// A vendor part resolved for PSpice.
struct VPart {
    idx: usize,
    path: PathBuf,
    model: String,
}

/// Vendor parts of `c` whose model is Cadence-encrypted (by part id), resolved against `base_dir`. Parts whose
/// model cannot be found are left to the normal path, which reports them.
pub fn encrypted_parts(c: &Circuit, base_dir: &Path) -> Vec<String> {
    let resolved = crate::accurate::resolve_vendor_parts(c, base_dir);
    encrypted_parts_resolved(c, &resolved)
}

/// [`encrypted_parts`] from the resolve pass the run already did.
pub(crate) fn encrypted_parts_resolved(c: &Circuit, resolved: &crate::accurate::ResolvedVendor) -> Vec<String> {
    let mut libs: HashMap<PathBuf, Library> = HashMap::new();
    // one read per model file: the marker test read the whole file once per part, which for a 1 MB vendor
    // library at 2 000 instances was 2 GB of reads
    let mut marked: HashMap<PathBuf, bool> = HashMap::new();
    let mut out = vec![];
    for (i, p) in c.parts.iter().enumerate() {
        if !crate::accurate::has_vendor_model(p) {
            continue;
        }
        let Some(Ok((path, model))) = resolved.get(i).and_then(|r| r.as_ref()) else { continue };
        // cheap first test: a file without the plain-text marker has no Cadence-encrypted block (no parse needed;
        // every vendor-model Simulate passes here)
        let is_marked = *marked
            .entry(path.clone())
            .or_insert_with(|| std::fs::read(path).map(|b| b.windows(7).any(|w| w.eq_ignore_ascii_case(b"$CDNENC"))).unwrap_or(false));
        if !is_marked {
            continue;
        }
        if def_encryption(&mut libs, path, model, p).is_some_and(|m| is_cdnenc(&m)) {
            out.push(p.id.clone());
        }
    }
    out
}

/// The encryption marker of a part's definition (its closure), if any.
fn def_encryption(libs: &mut HashMap<PathBuf, Library>, path: &Path, model: &str, p: &bs_engine::Part) -> Option<String> {
    let lib = libs.entry(path.to_path_buf()).or_insert_with(|| {
        let mut l = Library::with_search(default_search_dirs());
        l.load_file(path);
        l
    });
    let fid = lib.file_index(path).unwrap_or(0);
    if let Some((_, m)) = &lib.files.get(fid)?.encrypted {
        return Some(m.clone());
    }
    let def = find_def(lib, fid, model, p)?;
    let deck = crate::deck::closure_full(lib, def);
    deck.encrypted.map(|e| e.2)
}

fn find_def(lib: &Library, fid: usize, model: &str, p: &bs_engine::Part) -> Option<DefRef> {
    let at_line = p.p.get("modelLine").and_then(|v| v.as_u64()).and_then(|ln| lib.at_line(fid, ln as usize)).filter(|d| match *d {
        DefRef::Subckt(i) => lib.subckts[i].name.eq_ignore_ascii_case(model),
        DefRef::Model(i) => lib.models[i].name.eq_ignore_ascii_case(model),
    });
    at_line.or_else(|| lib.find_subckt(model, Some(fid)).map(DefRef::Subckt)).or_else(|| lib.find_model(model, Some(fid)).map(DefRef::Model))
}

/// True when Simulate must run this circuit in PSpice (a part's model is Cadence-encrypted).
pub fn needs_pspice(c: &Circuit, base_dir: &Path) -> bool {
    crate::accurate::needs_accurate(c) && !encrypted_parts(c, base_dir).is_empty()
}

/// [`needs_pspice`] from the resolve pass the run already did.
pub(crate) fn needs_pspice_resolved(c: &Circuit, resolved: &crate::accurate::ResolvedVendor) -> bool {
    crate::accurate::needs_accurate(c) && !encrypted_parts_resolved(c, resolved).is_empty()
}

// ---------------------------------------------------------------- PSpice deck of a circuit

/// Code of the Diag [`simulate_pspice`] returns when PSpice is not available: the app then runs the circuit with the
/// parts' fitted behavioural models (approximate) and shows this Diag as a warning.
pub const E_PSPICE_MISSING: &str = "E_PSPICE_MISSING";

/// "These parts need PSpice, which is not here": the reason, the fallback and the steps for this OS.
pub fn missing_diag(parts: &[String]) -> Diag {
    let who = if parts.is_empty() { "Some parts".to_string() } else { parts.join(", ") };
    let verb = if parts.len() == 1 { "uses a vendor model" } else { "use vendor models" };
    Diag::error(
        E_PSPICE_MISSING,
        format!(
            "{who} {verb} encrypted by Cadence: only PSpice can run them, and {}. Simulate uses their fitted behavioural models, which are approximate.",
            missing_text()
        ),
        enable_steps(),
    )
    .with_parts(parts.iter().cloned())
}

fn err(msg: String, fix: &str, parts: Vec<String>) -> Diag {
    Diag::error(bs_engine::codes::E_MODEL, msg, fix).with_parts(parts)
}

/// A library file that defines `name` as `model` of `file`: `.SUBCKT name pins`, `X1 pins model`, `.ENDS` and a `.LIB`
/// of `file`, so that PSpice finds `model` in `file` first ([`pspice_netlist`]). Written once to
/// `%TEMP%\bspice-pspice\wrap\<hash>.lib`, with CRLF line ends (PSpice 23.1 misread a library with LF line ends: "Missing
/// .ENDS in .SUBCKT").
fn write_wrapper(name: &str, model: &str, pins: &[String], file: &Path) -> Result<PathBuf, String> {
    let lib = plain(&pspice_readable(file));
    let text = format!(
        "* BetterSPICE: {model} of {lib} as {name} (another library of the circuit defines {model} too)\r\n.SUBCKT {name} {p}\r\nX1 {p} {model}\r\n.ENDS {name}\r\n.LIB \"{lib}\"\r\n",
        p = pins.join(" ")
    );
    write_wrap_file(&text)
}

/// A library file that defines `name` as a copy of the `.model` card `card` (named `model`) of `file`, and a `.LIB` of
/// `file` for the names the card uses: the `.model` form of [`write_wrapper`]. PSpice gives every device of the netlist
/// the first `.model` of its name in the order of the `.LIB` cards, as it does for subcircuits (RV1-4: two diodes DX
/// from two libraries, IS 1e-14 and 1e-10, behind 1 kohm from 1 V both read 0.6294 V in PSpice, where ngspice with the
/// libraries' namespaces reads 0.6294 V and 0.4035 V).
fn write_model_wrapper(name: &str, model: &str, card: &str, file: &Path) -> Result<PathBuf, String> {
    let lib = plain(&pspice_readable(file));
    // the card with its name replaced: `.model DX D(...)` -> `.model DX__2 D(...)`
    let t = card.trim_start();
    let kw = t.split_whitespace().next().unwrap_or("");
    let rest = t[kw.len()..].trim_start();
    let named = rest.len() >= model.len() && rest.is_char_boundary(model.len()) && rest[..model.len()].eq_ignore_ascii_case(model);
    if !kw.eq_ignore_ascii_case(".model") || !named {
        return Err(format!("the .model card of {model} could not be read"));
    }
    let body = rest[model.len()..].replace("\r\n", "\n").replace('\n', "\r\n");
    let text = format!("* BetterSPICE: {model} of {lib} as {name} (another library of the circuit defines {model} too)\r\n{kw} {name}{body}\r\n.LIB \"{lib}\"\r\n");
    write_wrap_file(&text)
}

/// `text` as `%TEMP%\bspice-pspice\wrap\<hash>.lib`, written once.
fn write_wrap_file(text: &str) -> Result<PathBuf, String> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    let dir = std::env::temp_dir().join("bspice-pspice").join("wrap");
    let path = dir.join(format!("{:016x}.lib", h.finish()));
    if std::fs::read_to_string(&path).ok().as_deref() != Some(text) {
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(path)
}

fn clean_id(id: &str) -> String {
    id.to_ascii_uppercase().chars().map(|ch| if ch.is_ascii_alphanumeric() || ch == '_' { ch } else { '_' }).collect()
}

/// PSpice netlist of the circuit (no analysis, no `.END`): our parts in PSpice syntax, each vendor model through a
/// `.LIB` of its original file and an instance in its pin order. Errors name the parts PSpice cannot run.
pub fn pspice_netlist(c: &Circuit, base_dir: &Path, ac_source: Option<&str>) -> Result<(String, Vec<Diag>), Vec<Diag>> {
    let resolved = crate::accurate::resolve_vendor_parts(c, base_dir);
    pspice_netlist_resolved(c, base_dir, ac_source, &resolved)
}

/// [`pspice_netlist`] from the resolve pass the run already did.
fn pspice_netlist_resolved(c: &Circuit, base_dir: &Path, ac_source: Option<&str>, resolved: &crate::accurate::ResolvedVendor) -> Result<(String, Vec<Diag>), Vec<Diag>> {
    let mut diags = vec![];
    let mut errors = vec![];
    let mut cat = None;
    let mut vendor: Vec<VPart> = vec![];
    for (i, p) in c.parts.iter().enumerate() {
        if crate::accurate::has_vendor_model(p) {
            let got = match resolved.get(i).and_then(|r| r.as_ref()) {
                Some(Ok((path, model))) => Ok((path.clone(), model.clone())),
                Some(Err(d)) => Err(d.clone()),
                None => crate::accurate::resolve_part(p, base_dir, &mut cat),
            };
            match got {
                Ok((path, model)) => vendor.push(VPart { idx: i, path, model }),
                Err(d) => errors.push(d),
            }
        } else if p.kind == "subckt" {
            errors.push(err(format!("{} is a subcircuit part without a vendor model (p.model / p.lib).", p.id), "Assign a model to it (Assign modelâ€¦).", vec![p.id.clone()]));
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    let vset: BTreeSet<usize> = vendor.iter().map(|v| v.idx).collect();
    let mut rest = c.clone();
    rest.parts = c.parts.iter().enumerate().filter(|(i, _)| !vset.contains(i)).map(|(_, p)| p.clone()).collect();
    let base = bs_engine::export::to_spice_ac(&rest, ac_source);
    let mut out = String::from("* BetterSPICE export for PSpice\n");
    for line in base.lines().skip(2) {
        let low = line.trim().to_ascii_lowercase();
        if low.starts_with(".model") && low.contains(" vdmos(") {
            let id = line.split_whitespace().nth(1).unwrap_or("").trim_start_matches("MV_M").to_string();
            let pid = rest.parts.iter().find(|p| clean_id(&p.id) == id || format!("M{}", clean_id(&p.id)) == id).map(|p| p.id.clone()).unwrap_or(id);
            errors.push(err(format!("{pid} uses the built-in VDMOS power-MOSFET model, which PSpice does not have. This circuit runs in PSpice because of its encrypted vendor models."), "Assign a vendor MOSFET model (a PSpice .model or subcircuit) to it, or replace the encrypted part with an unencrypted model.", vec![pid]));
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    for p in &rest.parts {
        // only parts the exporter could not express (its "not exported" comment) are left out
        let tag = format!("* {} ({}) on ", p.id, p.kind);
        if base.lines().any(|l| l.starts_with(&tag) && l.ends_with("not exported")) {
            diags.push(Diag::warning(bs_engine::codes::E_MODEL, format!("{} ({}) has no vendor model. It is left out of the PSpice run.", p.id, p.kind), "Assign a vendor model to it, or use the live view for this circuit.").with_parts([p.id.clone()]));
        }
    }
    // instances must not repeat a card name (ids `U1` and `u1`)
    let mut taken: BTreeSet<String> = bs_engine::export::card_names(&base).into_iter().collect();
    let mut libs: HashMap<PathBuf, Library> = HashMap::new();
    let mut lib_cards: Vec<String> = vec![];
    let mut inst = String::new();
    let mut need_ngspice: Vec<String> = vec![];
    // the file each subcircuit name of the instances is first called from, and the wrapper names of the others
    let mut root_file: HashMap<String, PathBuf> = HashMap::new();
    let mut wrapped: HashMap<(PathBuf, String), String> = HashMap::new();
    for v in &vendor {
        let p = &c.parts[v.idx];
        let lib = libs.entry(v.path.clone()).or_insert_with(|| {
            let mut l = Library::with_search(default_search_dirs());
            l.load_file(&v.path);
            l
        });
        let fid = lib.file_index(&v.path).unwrap_or(0);
        if let Some((line, m)) = &lib.files[fid].encrypted {
            if !is_cdnenc(m) {
                errors.push(err(format!("{}: {} is encrypted for another simulator ({m}, {}:{line}). Neither PSpice nor ngspice can run it.", p.id, v.model, v.path.display()), "Pick an unencrypted model of the same part, or a PSpice version of it.", vec![p.id.clone()]));
                continue;
            }
        }
        let Some(def) = find_def(lib, fid, &v.model, p) else {
            errors.push(err(format!("{}: no .subckt or .model named {} in {}.", p.id, v.model, v.path.display()), "Check the model name (bspice models parse <file> lists them).", vec![p.id.clone()]));
            continue;
        };
        let deck = crate::deck::closure_full(lib, def);
        let enc = deck.encrypted.as_ref().map(|e| e.2.clone());
        if let Some(m) = &enc {
            if !is_cdnenc(m) {
                errors.push(err(format!("{}: {} contains a block encrypted for another simulator ({m}). PSpice cannot run it.", p.id, v.model), "Pick an unencrypted model of the same part.", vec![p.id.clone()]));
                continue;
            }
        }
        // a plain model whose text only ngspice runs (LTspice syntax, which the converter rewrites): not in PSpice
        let dialect = lib.files[fid].features.dialect();
        if enc.is_none() && dialect == "ltspice" {
            need_ngspice.push(format!("{} ({} from {}, LTspice syntax)", p.id, v.model, v.path.display()));
            continue;
        }
        if !deck.resolved.is_empty() {
            // dependencies its file does not define: PSpice must see their files too
            for r in &deck.resolved {
                let f = lib.files[r.file].path.clone();
                let card = format!(".LIB \"{}\"", plain(&pspice_readable(&f)));
                if !lib_cards.contains(&card) {
                    lib_cards.push(card);
                }
            }
        }
        // a subcircuit name another library of this circuit defines first: PSpice calls the first definition it finds for
        // an instance of the netlist, so two parts of that name from two files both ran the first file's (PSpice 23.1,
        // two plain libraries defining AMP as 1 kohm and 2 kohm: 1 mA in both), where a call from inside a library
        // file is found in that file first (helpers of the same name in two files stay apart, and a wrapper file that
        // .LIBs the second file calls the second file's AMP: 0.5 mA). The part is called through such a wrapper.
        let mut call = v.model.clone();
        let mut card = format!(".LIB \"{}\"", plain(&pspice_readable(&v.path)));
        // the same for a `.model` (a plain card: an encrypted one cannot be copied), in the name space of models (RV1-4)
        if let DefRef::Model(mi) = def {
            let m = &lib.models[mi];
            let key = format!("model:{}", v.model.to_ascii_uppercase());
            let first = root_file.entry(key.clone()).or_insert_with(|| v.path.clone()).clone();
            if first != v.path && !m.encrypted && m.parent.is_none() {
                let known = wrapped.get(&(v.path.clone(), key.clone())).cloned();
                let name = match known {
                    Some(n) => n,
                    None => {
                        let n = (2..).map(|k| format!("{}__{k}", v.model)).find(|n| !root_file.contains_key(&format!("model:{}", n.to_ascii_uppercase())) && !wrapped.values().any(|w| w.eq_ignore_ascii_case(n))).unwrap_or_default();
                        wrapped.insert((v.path.clone(), key.clone()), n.clone());
                        n
                    }
                };
                match write_model_wrapper(&name, &v.model, &m.card, &v.path) {
                    Ok(w) => {
                        call = name;
                        card = format!(".LIB \"{}\"", plain(&w));
                    }
                    Err(e) => {
                        errors.push(err(format!("{}: {} is also the name of a .model in {}, and the wrapper that keeps them apart could not be written ({e}).", p.id, v.model, first.display()), "Check that the temporary folder is writable.", vec![p.id.clone()]));
                        continue;
                    }
                }
            }
        }
        if let DefRef::Subckt(si) = def {
            let key = v.model.to_ascii_uppercase();
            let first = root_file.entry(key.clone()).or_insert_with(|| v.path.clone()).clone();
            if first != v.path {
                let pins = lib.subckts[si].pins.clone();
                let known = wrapped.get(&(v.path.clone(), key.clone())).cloned();
                let name = match known {
                    Some(n) => n,
                    None => {
                        let n = (2..).map(|k| format!("{}__{k}", v.model)).find(|n| !root_file.contains_key(&n.to_ascii_uppercase()) && !wrapped.values().any(|w| w.eq_ignore_ascii_case(n))).unwrap_or_default();
                        wrapped.insert((v.path.clone(), key.clone()), n.clone());
                        n
                    }
                };
                match write_wrapper(&name, &v.model, &pins, &v.path) {
                    Ok(w) => {
                        call = name;
                        card = format!(".LIB \"{}\"", plain(&w));
                    }
                    Err(e) => {
                        errors.push(err(format!("{}: {} is also the name of a subcircuit in {}, and the wrapper that keeps them apart could not be written ({e}).", p.id, v.model, first.display()), "Check that the temporary folder is writable.", vec![p.id.clone()]));
                        continue;
                    }
                }
            }
        }
        if !lib_cards.contains(&card) {
            lib_cards.push(card);
        }
        let nets: Vec<String> = p.nets.iter().map(|&n| bs_engine::export::spice_net_name(c, n)).collect();
        let id = clean_id(&p.id);
        match def {
            DefRef::Model(mi) => {
                let mt = lib.models[mi].mtype.to_ascii_uppercase();
                let prefix = match mt.as_str() {
                    "D" => 'D',
                    "NPN" | "PNP" | "LPNP" => 'Q',
                    "NMOS" | "PMOS" => 'M',
                    "NJF" | "PJF" => 'J',
                    other => {
                        errors.push(err(format!("{}: {} is a .model of type {other}, which PSpice cannot instantiate on this part.", p.id, v.model), "Use a D/NPN/PNP/NMOS/PMOS/NJF/PJF model or a subcircuit.", vec![p.id.clone()]));
                        continue;
                    }
                };
                let mut nodes = nets.clone();
                if prefix == 'M' && nodes.len() == 3 {
                    nodes.push(nodes[2].clone());
                }
                let id = crate::accurate::free_name(&mut taken, prefix, &id);
                let size = crate::accurate::instance_size(p, prefix, false);
                let size: String = if prefix == 'M' {
                    size.iter().map(|(k, v)| format!(" {k}={v:e}")).collect()
                } else if size.is_empty() {
                    String::new()
                } else {
                    // PSpice takes the area as a bare number, and no M
                    format!(" {:e}", size.iter().map(|(_, v)| v).product::<f64>())
                };
                inst.push_str(&format!("{prefix}{id} {} {call}{size}\n", nodes.join(" ")));
            }
            DefRef::Subckt(si) => {
                let id = crate::accurate::free_name(&mut taken, 'X', &id);
                let npins = lib.subckts[si].pins.len();
                let pin_names = lib.subckts[si].pins.clone();
                let map: Vec<usize> = match p.p.get("pinmap").and_then(|x| x.as_array()) {
                    Some(a) => a.iter().filter_map(|x| x.as_u64().map(|u| u as usize)).collect(),
                    None => (0..nets.len().min(npins)).collect(),
                };
                let mut nodes: Vec<Option<String>> = vec![None; npins];
                for (k, &sp) in map.iter().enumerate() {
                    if sp < npins && k < nets.len() {
                        nodes[sp] = Some(nets[k].clone());
                    }
                }
                let mut ties = vec![];
                let nodes: Vec<String> = nodes
                    .into_iter()
                    .enumerate()
                    .map(|(k, n)| {
                        n.unwrap_or_else(|| {
                            let nn = format!("{id}_NC{k}");
                            if pin_names.get(k).map(|q| matches!(q.to_ascii_lowercase().as_str(), "tcase" | "tc" | "t_case" | "tamb" | "ta")).unwrap_or(false) {
                                inst.push_str(&format!("V{id}_TC{k} {nn} 0 25\n"));
                            } else {
                                ties.push(format!("R{id}_NC{k} {nn} 0 1e9\n"));
                            }
                            nn
                        })
                    })
                    .collect();
                if !ties.is_empty() {
                    diags.push(Diag::warning(bs_engine::codes::E_MODEL, format!("{}: {} subcircuit pin(s) of {} are not connected by the pin map. Tied to ground through 1 GΩ.", p.id, ties.len(), v.model), "Check the pin map if the part has enable / supply pins.").with_parts([p.id.clone()]));
                }
                inst.push_str(&format!("X{id} {} {call}\n", nodes.join(" ")));
                for t in ties {
                    inst.push_str(&t);
                }
            }
        }
    }
    if !need_ngspice.is_empty() {
        let enc = encrypted_parts_resolved(c, resolved);
        errors.push(err(
            format!(
                "This circuit needs two simulators: {} use Cadence-encrypted models that only PSpice can run, and {} only run in ngspice. BetterSPICE runs one circuit in one simulator.",
                enc.join(", "),
                need_ngspice.join("; ")
            ),
            "Replace one side: pick an unencrypted (or replacement) model for the encrypted part(s) so the circuit runs in ngspice, or a PSpice model of the other part(s) (PSpice runs PSpice syntax and digital U-devices natively).",
            enc.into_iter().chain(need_ngspice.iter().map(|s| s.split(' ').next().unwrap_or("").to_string())).collect(),
        ));
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    out.push_str("* vendor models (PSpice reads the original files)\n");
    for l in &lib_cards {
        out.push_str(l);
        out.push('\n');
    }
    out.push_str("* vendor-model instances\n");
    out.push_str(&inst);
    Ok((out, diags))
}

/// PSpice output variable of an ngspice save name: `v(out)` -> `V([OUT])`, `i(v1)` / `@r1[i]` / `@d1[id]` -> `I(R1)`.
fn probe_var(save: &str) -> Option<(String, String)> {
    let s = save.trim();
    if let Some(n) = s.strip_prefix("v(").and_then(|r| r.strip_suffix(')')) {
        return Some((format!("V([{n}])"), format!("V({})", n.to_ascii_uppercase())));
    }
    if let Some(e) = s.strip_prefix("i(").and_then(|r| r.strip_suffix(')')) {
        return Some((format!("I({})", e.to_ascii_uppercase()), format!("I({})", e.to_ascii_uppercase())));
    }
    if let Some(r) = s.strip_prefix('@') {
        let e = r.split('[').next()?;
        return Some((format!("I({})", e.to_ascii_uppercase()), format!("I({})", e.to_ascii_uppercase())));
    }
    None
}

/// Map PSpice messages onto our part ids: an element name in the message (`X_U1`, `XU1`, `R1`) names the part.
fn parts_in(msg: &str, c: &Circuit) -> Vec<String> {
    let words: Vec<String> = msg.split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_' || ch == '.')).filter(|w| !w.is_empty()).map(|w| w.to_ascii_uppercase()).collect();
    let mut out = vec![];
    for p in &c.parts {
        let id = clean_id(&p.id);
        if id.is_empty() {
            continue;
        }
        let hit = words.iter().any(|w| {
            let top = w.split('.').next().unwrap_or(w);
            top == id || (top.len() == id.len() + 1 && top.ends_with(&id) && top.chars().next().is_some_and(|c0| "RCLVIEGFHDQMJXKBST".contains(c0)))
        });
        if hit && !out.contains(&p.id) {
            out.push(p.id.clone());
        }
    }
    out
}

/// PSpice run of a circuit for Simulate: `.bsc` JSON + analysis (op | tran | ac | dc, params as
/// [`crate::accurate::simulate_accurate`]) -> `{engine: "pspice", analysis, netlist, waves, diags}`, waves in the
/// ngspice result shape (`V(NET)`, `I(R1)`), so everything downstream is shared.
pub fn simulate_pspice(c: &Circuit, analysis: &str, params: &serde_json::Value, base_dir: &Path) -> Result<serde_json::Value, Vec<Diag>> {
    let resolved = crate::accurate::resolve_vendor_parts(c, base_dir);
    simulate_pspice_resolved(c, analysis, params, base_dir, &resolved)
}

/// [`simulate_pspice`] from the resolve pass the run already did.
pub(crate) fn simulate_pspice_resolved(c: &Circuit, analysis: &str, params: &serde_json::Value, base_dir: &Path, resolved: &crate::accurate::ResolvedVendor) -> Result<serde_json::Value, Vec<Diag>> {
    if find_pspice().is_none() {
        let enc = encrypted_parts_resolved(c, resolved);
        return Err(vec![missing_diag(&enc)]);
    }
    let num = |keys: &[&str]| keys.iter().find_map(|k| params.get(*k)).and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(crate::text::spice_num)));
    let text = |keys: &[&str]| keys.iter().find_map(|k| params.get(*k)).and_then(|v| v.as_str()).map(|s| s.to_string());
    let first_src = || c.parts.iter().find(|p| matches!(p.kind.as_str(), "vsin" | "vdc" | "vpulse" | "isin" | "idc")).map(|p| p.id.clone());
    let bad = |m: &str| vec![Diag::error(bs_engine::codes::E_PARAM, m.to_string(), "Pass the missing analysis parameter.")];
    let mut notes: Vec<Diag> = vec![];
    let a = analysis.to_ascii_lowercase();
    let (cards, ac): (Vec<String>, Option<String>) = match a.as_str() {
        "op" | "dc_op" => (vec!["V_BSOP BSOP 0 0".into(), ".DC V_BSOP 0 1 1".into()], None),
        "tran" | "transient" => {
            let sim = c.file.sim.simulate.clone().unwrap_or_default();
            let stop = num(&["stop", "tstop"]).or(sim.stop).ok_or_else(|| bad("Transient needs a stop time."))?;
            let step = num(&["maxStep", "max_step", "tstep"]).or(sim.max_step).unwrap_or_else(|| bs_engine::autostep::default_max_step_ngspice(c, stop));
            let uic = matches!(params.get("uic"), Some(serde_json::Value::Bool(true))) || text(&["uic"]).is_some_and(|s| s.eq_ignore_ascii_case("yes") || s == "true");
            let m = text(&["method"]).unwrap_or_default().to_ascii_lowercase();
            if !m.is_empty() && m != "trap" {
                notes.push(Diag::warning("W_PSPICE", format!("Integration method \"{m}\" is not passed to PSpice. The run used PSpice's default."), "Nothing to do."));
            }
            (vec![format!(".TRAN {} {} 0 {}{}", fmt_num(step), fmt_num(stop), fmt_num(step), if uic { " SKIPBP" } else { "" })], None)
        }
        "ac" => {
            let src = text(&["source", "src"]).or_else(first_src).ok_or_else(|| bad("AC needs a source part."))?;
            let f1 = num(&["fStart", "fstart", "f_start"]).unwrap_or(1.0);
            let f2 = num(&["fStop", "fstop", "f_stop"]).unwrap_or(1e6);
            let ppd = num(&["ptsPerDec", "ppd", "pts_per_dec"]).unwrap_or(20.0);
            (vec![format!(".AC DEC {} {} {}", ppd.max(1.0) as u32, fmt_num(f1), fmt_num(f2))], Some(src))
        }
        "dc" => {
            let src = text(&["source", "src"]).ok_or_else(|| bad("DC sweep needs a source part."))?;
            let a0 = num(&["start"]).ok_or_else(|| bad("DC sweep needs start."))?;
            let b0 = num(&["stop"]).ok_or_else(|| bad("DC sweep needs stop."))?;
            let st = num(&["step"]).unwrap_or((b0 - a0) / 100.0);
            let up = clean_id(&src);
            let name = if up.starts_with('V') || up.starts_with('I') { up } else { format!("V{up}") };
            (vec![format!(".DC LIN {name} {} {} {}", fmt_num(a0), fmt_num(b0), fmt_num(st.abs()))], None)
        }
        other => return Err(bad(&format!("Unknown analysis `{other}` (op, tran, ac, dc)."))),
    };
    let (net, mut diags) = pspice_netlist_resolved(c, base_dir, ac.as_deref(), resolved)?;
    diags.extend(notes);
    let probes: Vec<String> = params.get("probes").and_then(|v| v.as_array()).map(|x| x.iter().filter_map(|y| y.as_str().map(|s| s.to_string())).collect()).unwrap_or_default();
    let points = crate::accurate::estimated_points(cards.last().map(|s| s.as_str()).unwrap_or(""));
    // ngspice syntax of the save list (nets of the circuit, element currents), then in PSpice syntax
    let ng_like = net.replace(".LIB", "*LIB");
    let full = crate::accurate::save_list(c, &ng_like, ac.is_some());
    let total = full.len();
    let (list, narrowed) = crate::accurate::save_for_run(full, &probes, points);
    if narrowed {
        diags.push(Diag::warning("W_SAVE_PROBES", format!("Long run (about {} points): only the {} probed signals were kept, not all {total} nets and currents.", points.round(), list.len()), "Click a net or part to add its trace, or shorten the run or raise the maximum step to keep everything."));
    }
    // PSpice has no current of a 3/4-terminal device or of an X instance as I(name): keep two-terminal ones
    let mut vars: Vec<(String, String, String)> = vec![]; // (pspice var, result name, raw)
    for s in &list {
        if let Some((pv, rn)) = probe_var(s) {
            if pv.starts_with("I(") {
                let e = &pv[2..pv.len() - 1];
                if e.starts_with('X') || e.starts_with('Q') || e.starts_with('M') || e.starts_with('J') {
                    continue;
                }
            }
            if !vars.iter().any(|v| v.0 == pv) {
                vars.push((pv, rn, s.clone()));
            }
        }
    }
    // the probed signals first; PSpice for TI keeps at most 4 traces per run when imported models are present
    // (its licence: "a minimum of 1 and a maximum of 4 traces"), so the probes are the ones kept
    let mut ordered: Vec<(String, String, String)> = vec![];
    for pr in &probes {
        if let Some(v) = vars.iter().find(|v| v.1.eq_ignore_ascii_case(pr)) {
            if !ordered.contains(v) {
                ordered.push(v.clone());
            }
        }
    }
    for v in &vars {
        if !ordered.contains(v) {
            ordered.push(v.clone());
        }
    }
    let limit = trace_limit();
    if ordered.len() > limit {
        let dropped = ordered.len() - limit;
        ordered.truncate(limit);
        diags.push(Diag::warning(
            "W_PSPICE_TRACES",
            format!(
                "PSpice for TI saves at most {limit} traces per run with imported vendor models. Kept {}, left out {dropped} other nets and currents.",
                ordered.iter().map(|v| v.1.as_str()).collect::<Vec<_>>().join(", ")
            ),
            "Probe the signals you want (at most 4). The run repeats with them. The full Cadence PSpice has no such limit.",
        ));
    }
    let vars = ordered;
    let mut lines: Vec<String> = net.lines().map(|l| l.to_string()).collect();
    lines.push(".OPTIONS NUMDGT=8 NOBIAS ADVCONV ITL4=40".into());
    lines.extend(cards.iter().cloned());
    lines.extend(probe_cards(&vars.iter().map(|v| v.0.clone()).collect::<Vec<_>>()));
    let deck_text = format!("{}\n.END\n", lines.join("\n"));
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    CANCEL.store(false, Ordering::SeqCst);
    PERCENT_BITS.store(u64::MAX, Ordering::SeqCst);
    if let Ok(mut s) = STARTED.lock() {
        *s = Some(Instant::now());
    }
    ACTIVE.store(true, Ordering::SeqCst);
    let per = Duration::from_secs(params.get("timeout").and_then(|t| t.as_u64()).unwrap_or(3600));
    let r = run_batch(&[Circ { lines, group: None }], per, true);
    ACTIVE.store(false, Ordering::SeqCst);
    let cancelled = CANCEL.swap(false, Ordering::SeqCst);
    let r = r.map_err(|e| vec![err(format!("PSpice could not run: {e}."), "Check the PSpice installation (BSPICE_PSPICE).", vec![])])?;
    let co = r.into_iter().next().unwrap_or_default();
    if cancelled {
        return Err(vec![Diag::error(bs_engine::codes::E_MODEL, "Simulation cancelled.".to_string(), "Run it again when ready.")]);
    }
    for w in &co.warnings {
        diags.push(Diag::warning("W_PSPICE", format!("PSpice: {w}"), "See the PSpice message. The result may be less accurate.").with_parts(parts_in(w, c)));
    }
    if !co.errors.is_empty() || co.data.is_empty() {
        let mut ds: Vec<Diag> = co.errors.iter().map(|e| err(format!("PSpice: {e}"), "Fix the named part or its model. PSpice runs the vendor model as written.", parts_in(e, c))).collect();
        if ds.is_empty() {
            ds.push(err("PSpice produced no result for this circuit.".to_string(), "Check the circuit. Run it again.", vec![]));
        }
        return Err(ds);
    }
    let s = &co.data[0];
    let op = a == "op" || a == "dc_op";
    let n = if op { 1 } else { s.x.len() };
    let mut series = vec![];
    for (j, name) in s.names.iter().enumerate() {
        let norm = name.replace(['[', ']'], "").to_ascii_uppercase();
        let (rn, raw) = vars.iter().find(|v| v.1.eq_ignore_ascii_case(&norm)).map(|v| (v.1.clone(), v.2.clone())).or_else(|| vars.get(j).map(|v| (v.1.clone(), v.2.clone()))).unwrap_or((norm.clone(), norm.to_ascii_lowercase()));
        let unit = if rn.starts_with("V(") { "V" } else if rn.starts_with("I(") { "A" } else { "" };
        let values: Vec<f64> = (0..n).map(|k| s.re[k].get(j).copied().unwrap_or(f64::NAN)).collect();
        let imag = if s.complex { Some((0..n).map(|k| s.im[k].get(j).copied().unwrap_or(0.0)).collect::<Vec<f64>>()) } else { None };
        series.push(serde_json::json!({ "name": rn, "raw": raw, "unit": unit, "values": values, "imag": imag }));
    }
    let (an, xname) = match a.as_str() {
        "op" | "dc_op" => ("op", ""),
        "tran" | "transient" => ("tran", "time"),
        "ac" => ("ac", "frequency"),
        _ => ("dc", "v-sweep"),
    };
    let waves = serde_json::json!({ "analysis": an, "plot": format!("pspice-{an}"), "x_name": xname, "x": if op { vec![] } else { s.x.clone() }, "series": series, "warnings": [] });
    diags.push(Diag::warning(
        "I_PSPICE",
        format!("Ran in PSpice ({}): {} use Cadence-encrypted vendor models. The whole circuit ran there.", find_pspice().map(|p| p.display().to_string()).unwrap_or_default(), encrypted_parts_resolved(c, resolved).join(", ")),
        "Nothing to do.",
    ));
    Ok(serde_json::json!({ "engine": "pspice", "analysis": analysis, "netlist": deck_text, "waves": waves, "diags": diags }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CSD: &str = "#H\nSOURCE='PSPICE' VERSION='PSpice 23.1.0 (Nov 2018)'\nTITLE='* BSPC3'\nSUBTITLE=''\nANALYSIS='AC Sweep' SERIALNO='1'\nALLVALUES='NO' COMPLEXVALUES='YES' NODES='2'\nSWEEPVAR='Frequency' SWEEPMODE='LOG'\nXBEGIN='1.0E03' XEND='1.0E09'\n#N \n'V(OUT)' 'I(RL)' \n#C 1.0000000000E03 2\n1.0000068E00/-5.5909476E-06:1 1.0000068E-03/-5.5909476E-09:2 \n#C 1.5848931925E03 2\n9.0E-01/-1.0E-01:1 9.0E-04/-1.0E-04:2 \n#;\n#H\nTITLE='* BSPC4'\nSUBTITLE=''\nANALYSIS='DC Sweep'\nCOMPLEXVALUES='NO'\n#N \n'V(OUT)' 'I(RL)' 'I(VP)' \n#C 0.0000000000E00 3\n4.9897533E-01:1 4.9897533E-04:2 \n-1.0092612E-02:3 \n#C 1.0000000000E00 3\n4.9897533E-01:1 4.9897533E-04:2 -1.0092612E-02:3 \n#;\n";

    #[test]
    fn csdf_sections_real_and_complex() {
        let s = parse_csd(CSD);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].title, "* BSPC3", "SUBTITLE must not overwrite TITLE");
        assert!(s[0].complex && s[0].analysis == "AC Sweep");
        assert_eq!(s[0].names, vec!["V(OUT)", "I(RL)"]);
        assert_eq!(s[0].x, vec![1e3, 1.5848931925e3]);
        assert!((s[0].re[1][0] - 0.9).abs() < 1e-12 && (s[0].im[1][0] + 0.1).abs() < 1e-12);
        // values of one point split over two lines
        assert_eq!(s[1].re[0], vec![4.9897533e-1, 4.9897533e-4, -1.0092612e-2]);
        assert_eq!(s[1].re.len(), 2);
        let p = to_plot(&CircOut { data: vec![s[1].clone()], ..Default::default() }, true).unwrap();
        assert!(p.x.is_empty() && p.get("i(vp)").unwrap() == &vec![-1.0092612e-2], "op: first point only");
        let a = to_plot(&CircOut { data: vec![s[0].clone()], ..Default::default() }, false).unwrap();
        assert_eq!(a.cget("v(out)").unwrap()[0], (1.0000068, -5.5909476e-6));
    }

    #[test]
    fn listing_is_split_per_circuit_with_errors() {
        let out = "**** 10/24/26 04:47:16 **** PSpice 23.1.0 (30 January 2024) *** ID# 0 ********\n\n * BSPC0\n\n\n ****     CIRCUIT DESCRIPTION\n\nV1 1 0 DC 1\n* BSPC9 is a comment in the echo, not a title\n\n          JOB CONCLUDED\n**** 10/24/26 **** PSpice 23.1.0 ****\n\n * BSPC1\n\nX1 1 NOPE\n--------$\nERROR(ORPSIM-15108): Subcircuit NOPE used by X1 is undefined\n\n**** 10/24/26 **** PSpice 23.1.0 ****\n\n * BSPC2\nWARNING(ORPSIM-16534): Using high values of ITL4\nERROR -- Convergence problem in DC sweep\n    I(XDUT.X2.E_ABMGATE)      =    -3.4955600A\n";
        let m = split_out(out);
        assert_eq!(m.keys().copied().collect::<Vec<_>>(), vec![0, 1, 2]);
        assert!(m[&0].contains("JOB CONCLUDED") && !m[&0].contains("NOPE"));
        let (e, _) = messages(&m[&1]);
        assert_eq!(e, vec!["ERROR(ORPSIM-15108): Subcircuit NOPE used by X1 is undefined (at: X1 1 NOPE)".to_string()]);
        let (e, w) = messages(&m[&2]);
        assert_eq!(e, vec!["ERROR -- Convergence problem in DC sweep".to_string()], "the solver dump is not part of the message");
        assert_eq!(w.len(), 1);
    }

    #[test]
    fn probe_names_follow_the_ngspice_result_names() {
        assert_eq!(probe_var("v(OUT)"), Some(("V([OUT])".into(), "V(OUT)".into())));
        assert_eq!(probe_var("i(v1)"), Some(("I(V1)".into(), "I(V1)".into())));
        assert_eq!(probe_var("@r2[i]"), Some(("I(R2)".into(), "I(R2)".into())));
        assert_eq!(probe_var("@dd1[id]"), Some(("I(DD1)".into(), "I(DD1)".into())));
        assert_eq!(plain(Path::new(r"\\?\C:\x\y.lib")), r"C:\x\y.lib");
    }

    #[test]
    fn bench_circuit_in_pspice_syntax() {
        let b = &crate::ic::opamp_benches(&["inp", "inn", "vp", "vn", "out"], 5.0, 1e-3)[0];
        let c = bench_circ(b, Path::new("C:/m/x.lib"), 'X', "OPA1");
        let t = c.lines.join("\n");
        assert!(t.starts_with(".LIB \"C:/m/x.lib\"\n.OPTIONS RELTOL="), "{t}");
        assert!(t.contains("\nXDUT ") && t.contains(" OPA1\n"), "{t}");
        assert!(t.contains("\n.DC LIN VIN "), "{t}");
        // the vectors the op-amp measurements read come first (PSpice for TI keeps at most 4 traces)
        assert!(t.contains(".PROBE/CSDF V([bsout]) I(VP)"), "{t}");
        let op = bench_circ(&crate::ic::generic_bench(3)[0], Path::new("a.lib"), 'X', "G");
        let t = op.lines.join("\n");
        assert!(t.contains("V_BSOP BSOP 0 0\n.DC V_BSOP 0 1 1"), "an operating point is a one-step dummy sweep: {t}");
        let st = &crate::ic::opamp_benches(&["inp", "inn", "vp", "vn", "out"], 5.0, 1e-3)[3];
        let t = bench_circ(st, Path::new("a.lib"), 'X', "G").lines.join("\n");
        assert!(t.contains("\n.TRAN 1e-6 0.0012 0 1e-6"), "step ceiling = print step: {t}");
    }

    fn write(dir: &Path, name: &str, text: &str) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(name), text).unwrap();
    }

    #[test]
    fn deck_export_for_an_encrypted_part() {
        let dir = std::env::temp_dir().join(format!("bs-psp-deck-{}", std::process::id()));
        // a synthetic CDNENC block: the parser keeps only its marker, nothing inside is read
        write(&dir, "enc.lib", "* vendor\n.SUBCKT ENCBUF in out vcc vee\n$CDNENCSTART\n0011223344556677\n$CDNENCFINISH\n.ENDS ENCBUF\n");
        write(&dir, "plain.lib", ".SUBCKT PBUF in out vcc vee\nE1 out 0 in 0 1\n.ENDS\n");
        write(&dir, "lt.lib", ".SUBCKT LTBUF in out vcc vee\nL1 out 0 1u Rser=1\nE1 out 0 in 0 1\n.ENDS\n");
        let json = |m2: &str, lib2: &str| {
            format!(
                r#"{{"bsc":1,"name":"d","parts":[
              {{"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{{"v":1}}}},
              {{"id":"VP","type":"vdc","pins":[[0,8],[0,4]],"p":{{"v":5}}}},
              {{"id":"U1","type":"subckt","pins":[[0,0],[8,0],[0,8],[0,4]],"p":{{"model":"ENCBUF","lib":"enc.lib"}}}},
              {{"id":"U2","type":"subckt","pins":[[8,0],[12,0],[0,8],[0,4]],"p":{{"model":"{m2}","lib":"{lib2}"}}}},
              {{"id":"R1","type":"res","pins":[[12,0],[0,4]],"p":{{"r":1000}}}},
              {{"id":"G","type":"gnd","pins":[[0,4]]}}],"wires":[],"labels":[{{"name":"OUT","at":[12,0]}}]}}"#
            )
        };
        let c = bs_engine::load(&json("PBUF", "plain.lib")).unwrap();
        assert_eq!(encrypted_parts(&c, &dir), vec!["U1".to_string()]);
        assert!(needs_pspice(&c, &dir));
        let (net, d) = pspice_netlist(&c, &dir, None).unwrap_or_else(|e| panic!("{e:?}"));
        assert!(d.is_empty(), "{d:?}");
        assert!(net.contains("R1 OUT 0 1e3") && net.contains("V1 ") && net.contains("VP "), "{net}");
        assert_eq!(net.matches(".LIB \"").count(), 2, "{net}");
        assert!(net.contains("enc.lib\"") && net.contains("plain.lib\""), "{net}");
        assert!(net.contains("XU1 ") && net.contains(" ENCBUF\n") && net.contains(" OUT N_0_8 0 PBUF\n"), "{net}");
        assert!(!net.contains("0011223344"), "never copies encrypted text");
        // a plain circuit (no encrypted part) does not need PSpice
        let plain_only = bs_engine::load(&json("PBUF", "plain.lib").replace("\"model\":\"ENCBUF\",\"lib\":\"enc.lib\"", "\"model\":\"PBUF\",\"lib\":\"plain.lib\"")).unwrap();
        assert!(!needs_pspice(&plain_only, &dir));
        // mixed: an LTspice-syntax model next to an encrypted one names both parts and the way out
        let c = bs_engine::load(&json("LTBUF", "lt.lib")).unwrap();
        let e = pspice_netlist(&c, &dir, None).unwrap_err();
        assert!(e[0].message.contains("two simulators") && e[0].message.contains("U1") && e[0].message.contains("U2"), "{:?}", e[0]);
        assert!(e[0].fix.contains("replacement") || e[0].fix.contains("unencrypted"), "{:?}", e[0].fix);
        assert!(e[0].parts.contains(&"U1".to_string()) && e[0].parts.contains(&"U2".to_string()));
        // AC: the source gets AC 1
        let c = bs_engine::load(&json("PBUF", "plain.lib")).unwrap();
        let (net, _) = pspice_netlist(&c, &dir, Some("V1")).unwrap();
        assert!(net.contains("AC 1"), "{net}");
        // PSpice errors name our parts
        assert_eq!(parts_in("ERROR(ORPSIM-15108): Subcircuit NOPE used by XU2 is undefined", &c), vec!["U2".to_string()]);
        assert_eq!(parts_in("Convergence: XU1.X2.E1 failed", &c), vec!["U1".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// RV1-4: a `.model` name two libraries of a PSpice-path circuit define: PSpice gives both devices the first one (two
    /// diodes DX, IS 1e-14 and 1e-10, behind 1 kohm from 1 V read 0.6294 V both, where ngspice with the namespaces reads
    /// 0.6294 V and 0.4035 V). The second device calls a renamed copy of its own library's card.
    #[test]
    #[cfg(windows)] // reads the wrapper path from the deck, which is in Windows form
    fn a_model_name_of_two_libraries_is_called_through_a_wrapper() {
        let dir = std::env::temp_dir().join(format!("bs-psp-mwrap-{}", std::process::id()));
        write(&dir, "enc.lib", "* vendor\n.SUBCKT ENCBUF in out vcc vee\n$CDNENCSTART\n0011223344556677\n$CDNENCFINISH\n.ENDS ENCBUF\n");
        write(&dir, "c.lib", "* lib c\n.model DX D(IS=1e-14 N=1)\n");
        write(&dir, "d.lib", "* lib d\n.model DX D(IS=1e-10\n+ N=1)\n");
        let json = r#"{"bsc":1,"name":"w","parts":[
              {"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":1}},
              {"id":"VP","type":"vdc","pins":[[0,8],[0,4]],"p":{"v":5}},
              {"id":"U1","type":"subckt","pins":[[0,0],[8,0],[0,8],[0,4]],"p":{"model":"ENCBUF","lib":"enc.lib"}},
              {"id":"DA","type":"subckt","pins":[[0,0],[0,4]],"p":{"model":"DX","lib":"c.lib"}},
              {"id":"DB","type":"subckt","pins":[[0,0],[0,4]],"p":{"model":"DX","lib":"d.lib"}},
              {"id":"DC","type":"subckt","pins":[[0,0],[0,4]],"p":{"model":"DX","lib":"d.lib"}},
              {"id":"G","type":"gnd","pins":[[0,4]]}],"wires":[],"labels":[]}"#;
        let c = bs_engine::load(json).unwrap();
        let (net, _) = pspice_netlist(&c, &dir, None).unwrap_or_else(|e| panic!("{e:?}"));
        assert!(net.contains("DDA N_0_0 0 DX\n"), "{net}");
        assert!(net.contains("DDB N_0_0 0 DX__2\n") && net.contains("DDC N_0_0 0 DX__2\n"), "{net}");
        let named = |f: &str| net.lines().any(|l| l.starts_with(".LIB") && (l.ends_with(&format!("\\{f}\"")) || l.ends_with(&format!("/{f}\""))));
        assert!(named("c.lib") && !named("d.lib"), "d.lib only through the wrapper: {net}");
        let wrap = net.lines().find(|l| l.starts_with(".LIB") && l.contains("bspice-pspice")).unwrap_or_else(|| panic!("{net}"));
        let path = wrap.trim_start_matches(".LIB \"").trim_end_matches('"');
        let t = std::fs::read_to_string(path).unwrap();
        // its own card under the new name, the .LIB of its file, CRLF line ends throughout
        assert!(t.contains("\r\n.model DX__2 D(IS=1e-10") && t.contains("N=1)\r\n.LIB \"") && t.ends_with("d.lib\"\r\n") && !t.replace("\r\n", "").contains('\n'), "{t:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Two parts whose subcircuits have the same name in two library files: the second is called through a wrapper
    /// library that `.LIB`s its own file (PSpice finds a name called from inside a library in that library first), the
    /// first and every part of the first file keep the plain name.
    #[test]
    #[cfg(windows)] // reads the wrapper path from the deck, which is in Windows form (on Linux the Wine form Z:...)
    fn a_subcircuit_name_of_two_libraries_is_called_through_a_wrapper() {
        let dir = std::env::temp_dir().join(format!("bs-psp-wrap-{}", std::process::id()));
        write(&dir, "enc.lib", "* vendor\n.SUBCKT ENCBUF in out vcc vee\n$CDNENCSTART\n0011223344556677\n$CDNENCFINISH\n.ENDS ENCBUF\n");
        write(&dir, "c.lib", "* lib c\n.SUBCKT AMP in out\nR1 in out 1k\n.ENDS\n");
        write(&dir, "d.lib", "* lib d\n.SUBCKT AMP in out\nR1 in out 2k\n.ENDS\n");
        let json = r#"{"bsc":1,"name":"w","parts":[
              {"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":1}},
              {"id":"VP","type":"vdc","pins":[[0,8],[0,4]],"p":{"v":5}},
              {"id":"U1","type":"subckt","pins":[[0,0],[8,0],[0,8],[0,4]],"p":{"model":"ENCBUF","lib":"enc.lib"}},
              {"id":"UA","type":"subckt","pins":[[0,0],[0,4]],"p":{"model":"AMP","lib":"c.lib"}},
              {"id":"UB","type":"subckt","pins":[[0,0],[0,4]],"p":{"model":"AMP","lib":"d.lib"}},
              {"id":"UC","type":"subckt","pins":[[0,0],[0,4]],"p":{"model":"AMP","lib":"d.lib"}},
              {"id":"G","type":"gnd","pins":[[0,4]]}],"wires":[],"labels":[]}"#;
        let c = bs_engine::load(json).unwrap();
        let (net, _) = pspice_netlist(&c, &dir, None).unwrap_or_else(|e| panic!("{e:?}"));
        assert!(net.contains("XUA N_0_0 0 AMP\n"), "{net}");
        assert!(net.contains("XUB N_0_0 0 AMP__2\n") && net.contains("XUC N_0_0 0 AMP__2\n"), "{net}");
        let named = |f: &str| net.lines().any(|l| l.starts_with(".LIB") && (l.ends_with(&format!("\\{f}\"")) || l.ends_with(&format!("/{f}\""))));
        assert!(named("c.lib") && !named("d.lib"), "d.lib only through the wrapper: {net}");
        let wrap = net.lines().find(|l| l.starts_with(".LIB") && l.contains("bspice-pspice")).unwrap_or_else(|| panic!("{net}"));
        let path = wrap.trim_start_matches(".LIB \"").trim_end_matches('"');
        let t = std::fs::read_to_string(path).unwrap();
        assert!(t.contains(".SUBCKT AMP__2 in out\r\nX1 in out AMP\r\n.ENDS AMP__2\r\n.LIB \"") && t.contains("d.lib\"\r\n"), "{t}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
