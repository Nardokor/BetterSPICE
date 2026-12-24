//! In-process ngspice runs for the model benches (one simulator per process: the validation
//! harness runs many worker processes). Each run selects the compat mode (`ltpsa` for raw vendor
//! text, native for converted decks), enforces a timeout and maps ngspice's "netlist line no. N"
//! back to the deck line.

use std::collections::HashMap;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// `ngbehavior=ltpsa`: LTspice + PSpice compatibility (raw vendor text).
    Ltpsa,
    /// No compat mode: the converter's ngspice-native output.
    Native,
}

/// Vectors of one analysis.
#[derive(Clone, Debug, Default)]
pub struct Plot {
    /// Scale (sweep / time / frequency), empty for `.op`.
    pub x: Vec<f64>,
    /// Real vectors, lower-case names (`v(out)`, `i(v1)` for `v1#branch`).
    pub v: HashMap<String, Vec<f64>>,
    /// Complex vectors for AC.
    pub c: HashMap<String, Vec<(f64, f64)>>,
    pub warnings: Vec<String>,
}

impl Plot {
    pub fn get(&self, name: &str) -> Option<&Vec<f64>> {
        self.v.get(&name.to_ascii_lowercase())
    }
    pub fn cget(&self, name: &str) -> Option<&Vec<(f64, f64)>> {
        self.c.get(&name.to_ascii_lowercase())
    }
    /// Reverse the point order (a DC sweep run from the other end, turned back).
    pub fn reverse(&mut self) {
        self.x.reverse();
        for v in self.v.values_mut() {
            v.reverse();
        }
        for v in self.c.values_mut() {
            v.reverse();
        }
    }
}

#[derive(Clone, Debug)]
pub struct NgFail {
    /// load | run | timeout | fatal | dll
    pub kind: &'static str,
    pub message: String,
    /// 1-based line of the loaded deck ngspice complained about.
    pub deck_line: Option<usize>,
    /// Every line number ngspice mentioned (in ltpsa mode the first can point past the deck because
    /// ngspice inserts its compatibility `.func` prelude).
    pub lines: Vec<usize>,
    /// ngspice became unusable in this process ("cannot recover"): the worker must restart.
    pub fatal: bool,
}

fn parse_line_no(s: &str) -> Option<usize> {
    let l = s.to_ascii_lowercase();
    for pat in ["netlist line no.", "error on line "] {
        if let Some(p) = l.find(pat) {
            if let Ok(n) = l[p + pat.len()..].trim_start().split(|c: char| !c.is_ascii_digit()).next().unwrap_or("").parse() {
                return Some(n);
            }
        }
    }
    None
}

/// ngspice output lines that only report what it is doing; they say nothing about why a run failed.
pub(crate) fn harmless_note(line: &str) -> bool {
    let l = line.trim().to_ascii_lowercase();
    const PREFIXES: &[&str] = &[
        "note: gnd in a subcircuit",
        "note: compatibility modes selected",
        "note: no compatibility mode selected",
        "note: starting dynamic gmin stepping",
        "note: starting true gmin stepping",
        "note: starting source stepping",
        "note: transient op started",
        // numparam warns once per P / S / X card whose line number it reuses; the error that follows is the reason
        "numparam warning: overwriting p,s or x line",
        "doing analysis at temp",
        "reducing trtol",
        "using sparse",
        "option cshunt:",
        "circuit:",
        "title:",
    ];
    PREFIXES.iter().any(|p| l.starts_with(p))
}

fn fail_from(kind: &'static str, e: &bs_ngspice::NgError) -> NgFail {
    let fatal = e.log.iter().chain(std::iter::once(&e.message)).any(|l| l.contains("cannot recover"));
    let lines: Vec<usize> = e.log.iter().chain(std::iter::once(&e.message)).filter_map(|l| parse_line_no(l)).collect();
    let deck_line = lines.first().copied();
    let msg = e
        .log
        .iter()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.contains("cannot recover") && !l.is_empty())
        .collect::<Vec<_>>();
    let mut dedup: Vec<String> = vec![];
    for m in msg {
        if !dedup.contains(&m) {
            dedup.push(m);
        }
    }
    // ngspice's informational notes ("gnd in a subcircuit ...", "Doing analysis at TEMP ...") come first in every
    // log; kept in the stored reason they hid the real error further down. They stay in `NgError::log`.
    let real: Vec<String> = dedup.iter().filter(|l| !harmless_note(l)).cloned().collect();
    let dedup = if real.is_empty() { dedup } else { real };
    let message = if dedup.is_empty() { e.message.clone() } else { dedup.join(" | ") };
    NgFail { kind: if fatal && kind == "run" { "fatal" } else { kind }, message, deck_line, lines, fatal }
}

/// By hand: `BSPICE_NG_DUMP=<folder>` keeps every deck a bench runs, numbered in order (`bspice models ngrun` reads them).
fn dump_deck(lines: &[String], mode: Mode) {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let Some(d) = std::env::var_os("BSPICE_NG_DUMP") else { return };
    let k = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let name = format!("{}-{k:05}-{}.cir", std::process::id(), if mode == Mode::Ltpsa { "ltpsa" } else { "native" });
    dump_file(&std::path::Path::new(&d).join(name), &(lines.join("\n") + "\n"));
}

/// A file somebody asked for by hand (`BSPICE_*_DUMP`): the run goes on without it, and says so.
pub(crate) fn dump_file(path: &std::path::Path, text: &str) {
    if let Err(e) = std::fs::write(path, text) {
        eprintln!("cannot write {}: {e}", path.display());
    }
}

/// Processor time a process has used since it started (seconds). `handle`: a process handle with query rights, valid during the call.
#[cfg(windows)]
unsafe fn cpu_of(handle: windows_sys::Win32::Foundation::HANDLE) -> Option<f64> {
    use windows_sys::Win32::Foundation::FILETIME;
    let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut made, mut ended, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: the caller's handle; the four outputs are plain structs
    let ok = unsafe { windows_sys::Win32::System::Threading::GetProcessTimes(handle, &mut made, &mut ended, &mut kernel, &mut user) };
    let s = |t: FILETIME| (((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64) as f64 * 1e-7;
    (ok != 0).then(|| s(kernel) + s(user))
}

/// Processor time of a child process; it can still be read after the process ended.
#[cfg(windows)]
pub(crate) fn child_cpu(child: &std::process::Child) -> Option<f64> {
    use std::os::windows::io::AsRawHandle;
    // SAFETY: the handle belongs to `child`, which outlives the call
    unsafe { cpu_of(child.as_raw_handle() as _) }
}

#[cfg(not(windows))]
pub(crate) fn child_cpu(_child: &std::process::Child) -> Option<f64> {
    None
}

/// Processor time of this process.
#[cfg(windows)]
fn own_cpu() -> Option<f64> {
    // SAFETY: the pseudo handle of this process is always valid
    unsafe { cpu_of(windows_sys::Win32::System::Threading::GetCurrentProcess()) }
}

#[cfg(not(windows))]
fn own_cpu() -> Option<f64> {
    None
}

/// The work done since a start, for the budgets of a search over pin orders: processor time, and at least a sixth of the clock
/// ([`CpuLimit::WALL`]). By the clock alone a busy PC ended INA823's search before the supply it works on.
#[derive(Clone, Copy)]
pub(crate) struct Worked {
    at: std::time::Instant,
    cpu: Option<f64>,
}

impl Worked {
    pub(crate) fn start() -> Worked {
        Worked { at: std::time::Instant::now(), cpu: own_cpu() }
    }

    pub(crate) fn elapsed(&self) -> Duration {
        let wall = self.at.elapsed().as_secs_f64();
        let used = self.cpu.zip(own_cpu()).map_or(wall, |(a, b)| (b - a).max(wall / CpuLimit::WALL).min(wall));
        Duration::from_secs_f64(used)
    }
}

/// A time limit in processor time. On a busy PC a run gets a part of a processor: 20 s on the clock were 3 s of work, and parts that
/// need 5 s ended as "did not finish".
pub(crate) struct CpuLimit {
    limit: f64,
    start: Option<f64>,
}

impl CpuLimit {
    /// The clock may run this many times the limit.
    const WALL: f64 = 6.0;

    pub(crate) fn new(limit: Duration, cpu: Option<f64>) -> CpuLimit {
        CpuLimit { limit: limit.as_secs_f64(), start: cpu }
    }

    /// After `wall` seconds on the clock and with the processor time `cpu`: how long to wait on, or None at the limit. Little work
    /// in a while is no sign of a dead process: below normal priority on a full PC, 94 runs of 0.2 s of work in all took 4 to 9 s.
    pub(crate) fn left(&self, wall: f64, cpu: Option<f64>) -> Option<Duration> {
        if wall < self.limit {
            return Some(Duration::from_secs_f64(self.limit - wall));
        }
        let (start, now) = (self.start?, cpu?);
        let used = now - start;
        if used >= self.limit || wall >= Self::WALL * self.limit {
            return None;
        }
        Some(Duration::from_secs_f64((self.limit - used).clamp(0.25, 5.0)))
    }

    /// Whether a run with the limit `t` fits in what is left after `wall` seconds on the clock and with the processor time `cpu`.
    fn room(&self, t: f64, wall: f64, cpu: Option<f64>) -> bool {
        let limit = 0.9 * self.limit;
        match (self.start, cpu) {
            (Some(start), Some(now)) => now - start + t <= limit && wall + Self::WALL * t <= Self::WALL * limit,
            _ => wall + t <= limit,
        }
    }
}

std::thread_local! {
    /// The time limit of the job this worker runs, as the driver counts it, and the clock at the start of the job.
    static JOB: std::cell::RefCell<Option<(CpuLimit, std::time::Instant)>> = const { std::cell::RefCell::new(None) };
}

/// A job starts, with `limit` for all of it (zero: none). The driver kills the worker at that limit.
pub(crate) fn job_starts(limit: Duration) {
    let new = (!limit.is_zero()).then(|| (CpuLimit::new(limit, own_cpu()), std::time::Instant::now()));
    JOB.with(|j| *j.borrow_mut() = new);
}

/// Whether a run of `t` at the most ends before the driver kills the job. A tenth of the limit is kept for the work between the runs.
pub(crate) fn job_has_room(t: Duration) -> bool {
    JOB.with(|j| j.borrow().as_ref().is_none_or(|(l, t0)| l.room(t.as_secs_f64(), t0.elapsed().as_secs_f64(), own_cpu())))
}

/// Load `lines` (title first; `.end` appended when missing) in `mode` and run its analysis.
pub fn run(lines: &[String], mode: Mode, timeout: Duration) -> Result<Plot, NgFail> {
    dump_deck(lines, mode);
    let ng = bs_ngspice::NgSpice::get(None).map_err(|e| NgFail { kind: "dll", message: e.to_string(), deck_line: None, lines: vec![], fatal: true })?;
    let mut s = ng.session();
    if s.is_running() {
        // a run that ignored its time limit is still going: a netlist loaded now waits for it for good
        return Err(NgFail { kind: "timeout", message: "an earlier run of this ngspice never stopped.".into(), deck_line: None, lines: vec![], fatal: true });
    }
    let mode_cmd = match mode {
        Mode::Ltpsa => "set ngbehavior=ltpsa",
        Mode::Native => "unset ngbehavior",
    };
    // `.options cshunt=1e-15` (relax level 5) leaves the interpreter variable `cshunt_value` behind, and every circuit loaded after it in this process
    // got a 1 fF capacitor on its nodes, up to the end of the worker: LM6164_NSC read 93.9 MHz after OP237E_LT's failed transient
    // and 129.8 MHz alone, HA5101's step failed at level 0 and its slew read 8.6e11 V/s instead of 9.8e6.
    let _ = s.command("unset cshunt_value");
    let _ = s.command(mode_cmd);
    s.load_netlist(lines).map_err(|e| fail_from("load", &e))?;
    s.bg_run().map_err(|e| fail_from("run", &e))?;
    let t0 = std::time::Instant::now();
    let limit = CpuLimit::new(timeout, own_cpu());
    let waited = loop {
        let left = limit.left(t0.elapsed().as_secs_f64(), own_cpu());
        match s.wait(left.unwrap_or(Duration::ZERO)) {
            Err(e) if e.code == "NG_TIMEOUT" && left.is_some() => {}
            r => break r,
        }
    };
    if let Err(e) = waited {
        if e.code == "NG_TIMEOUT" {
            crate::ic::opamp_debug(&format!("ngspice over {:.0} s: {}", timeout.as_secs_f64(), lines.iter().rev().find(|l| l.starts_with('.')).cloned().unwrap_or_default()));
            let _ = s.halt();
            let _ = s.wait(Duration::from_secs(5));
            crate::ic::opamp_debug(&format!("ngspice halted: {}", !s.is_running()));
            // a halted background run leaves ngspice's bg thread in a state where later runs can hang:
            // treat it as fatal so the worker process restarts
            return Err(NgFail { kind: "timeout", message: format!("ngspice did not finish within {:.0} s.", timeout.as_secs_f64()), deck_line: None, lines: vec![], fatal: true });
        }
        return Err(fail_from("run", &e));
    }
    let plot = s.current_plot();
    let names = s.vector_names(Some(&plot));
    if names.is_empty() || plot.to_ascii_lowercase().starts_with("const") {
        return Err(NgFail { kind: "run", message: "ngspice produced no result vectors (the analysis did not run).".into(), deck_line: None, lines: vec![], fatal: false });
    }
    let mut p = Plot::default();
    let lower_plot = plot.to_ascii_lowercase();
    let is_ac = lower_plot.starts_with("ac");
    let scale = names
        .iter()
        .find(|n| {
            let l = n.to_ascii_lowercase();
            l == "time" || l == "frequency" || l.ends_with("-sweep") || l == "temp-sweep"
        })
        .cloned();
    for raw in &names {
        let Ok(data) = s.vector_complex(&format!("{plot}.{raw}")) else { continue };
        let l = raw.to_ascii_lowercase();
        let key = if let Some(dev) = l.strip_suffix("#branch") {
            format!("i({dev})")
        } else if l.starts_with("v(") || l.starts_with("i(") || l.starts_with('@') {
            l.clone()
        } else {
            format!("v({l})")
        };
        if Some(raw) == scale.as_ref() {
            p.x = data.iter().map(|d| d.0).collect();
            continue;
        }
        if is_ac {
            p.c.insert(key, data);
        } else {
            p.v.insert(key, data.iter().map(|d| d.0).collect());
        }
    }
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn harmless_notes_do_not_hide_the_error() {
        let mk = |lines: &[&str]| bs_ngspice::NgError { code: "NG_RUN", message: "x".into(), fix: String::new(), log: lines.iter().map(|s| s.to_string()).collect() };
        let f = fail_from(
            "run",
            &mk(&[
                "Note: gnd in a subcircuit is not set to 0 automatically",
                "Note: Compatibility modes selected: ps lt a",
                "Doing analysis at TEMP = 27.000000 and TNOM = 27.000000",
                "Reducing trtol to 1 for xspice 'A' devices",
                "Option cshunt: 4 capacitors added with 1e-15 F each",
                "Warning: singular matrix:  check node bsp0",
                "Error: Transient op failed, timestep too small",
            ]),
        );
        assert_eq!(f.message, "Warning: singular matrix:  check node bsp0 | Error: Transient op failed, timestep too small");
        // only notes: keep them rather than an empty reason
        let f = fail_from("run", &mk(&["Note: gnd in a subcircuit is not set to 0 automatically"]));
        assert!(f.message.starts_with("Note: gnd"));
    }

    /// The cshunt setting of one run must not reach the next one: without the library this is a loud skip (and a
    /// failure under `BS_REQUIRE_ALL=1`), never a silent pass.
    #[test]
    fn cshunt_of_one_run_does_not_reach_the_next() {
        bs_ngspice::require_ngspice!();
        let deck = |opt: &str| -> Vec<String> { ["* t", "V1 a 0 1", "R1 a b 1k", "R2 b 0 1k", opt, ".op"].iter().map(|s| s.to_string()).collect() };
        run(&deck(".options cshunt=1e-15"), Mode::Ltpsa, Duration::from_secs(20)).unwrap();
        run(&deck("* none"), Mode::Ltpsa, Duration::from_secs(20)).unwrap();
        let ng = bs_ngspice::NgSpice::get(None).unwrap();
        let o = ng.session().command_output("set");
        assert!(!o.iter().any(|l| l.contains("cshunt_value")), "{o:?}");
    }

    #[test]
    fn a_time_limit_counts_the_processor_time() {
        let limit = || CpuLimit::new(Duration::from_secs(20), Some(100.0));
        // an idle PC: 20 s on the clock are 20 s of work
        assert_eq!(limit().left(5.0, Some(105.0)), Some(Duration::from_secs(15)));
        assert_eq!(limit().left(20.0, Some(120.0)), None);
        // a busy one: 3 s of work in 20 s, so it goes on, up to 20 s of work or six times the limit
        assert_eq!(limit().left(20.0, Some(103.0)), Some(Duration::from_secs(5)));
        assert_eq!(limit().left(100.0, Some(120.5)), None);
        assert_eq!(limit().left(120.0, Some(112.0)), None);
        // 0.3 s of work in 24 s: a process that gets no processor time, not a dead one
        for wall in [20.0, 25.0, 30.0, 119.0] {
            assert!(limit().left(wall, Some(100.0 + 0.012 * wall)).is_some(), "{wall}");
        }
        // no processor time to read: the clock
        assert_eq!(CpuLimit::new(Duration::from_secs(20), None).left(20.0, None), None);
    }

    #[test]
    fn a_search_counts_its_work_and_not_the_clock() {
        let w = Worked::start();
        std::thread::sleep(Duration::from_millis(600));
        // the work first: without a gap it can equal the clock, so a clock read before it could be the smaller one
        let used = w.elapsed();
        let wall = w.at.elapsed();
        assert!(used >= Duration::from_millis(99) && used <= wall, "{used:?} of {wall:?}");
        assert!(Worked { cpu: None, ..w }.elapsed() >= Duration::from_millis(600));
    }

    #[test]
    fn a_run_starts_only_when_it_ends_before_the_job() {
        // 150 s for the job, 135 s of them for runs of 20 s at the most
        let job = CpuLimit::new(Duration::from_secs(150), Some(10.0));
        assert!(job.room(20.0, 115.0, Some(125.0)));
        assert!(!job.room(20.0, 116.0, Some(126.0)));
        // a busy PC: the clock may run six times as long
        assert!(job.room(20.0, 600.0, Some(60.0)));
        assert!(!job.room(20.0, 700.0, Some(60.0)));
        assert!(!CpuLimit::new(Duration::from_secs(150), None).room(20.0, 116.0, None));
    }

    #[test]
    fn line_numbers_are_parsed() {
        assert_eq!(parse_line_no("Error in netlist line no. 6, new internal line no. 5:"), Some(6));
        assert_eq!(parse_line_no("nothing"), None);
    }
}
