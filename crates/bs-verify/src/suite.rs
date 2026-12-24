//! Suite features of `bspice verify` beyond the point-by-point ngspice comparison (beta test suite, WP1):
//!
//! - `expect`: closed-form checks in the sidecar, evaluated on the engine's own result. A circuit whose parts have no
//!   ngspice export sets `"reference": "expect"` and is checked only against these numbers (the formula that gave each
//!   number is in the sidecar, written by `verification/tools/gen_suite.py`).
//! - `referenceNetlist`: a hand-written ngspice netlist next to the sidecar used as the reference instead of the
//!   export (`"reference": "netlist"`).
//! - noise analysis (`{"type": "noise", ...}`), compared with ngspice `.noise`.
//! - element-less nets: a net no element of the deck touches (the open null pins of an 8-pin op-amp) is left out of
//!   the default signal list instead of failing with "ngspice has no vector" (D25).
//! - thread cap and free-memory check (D17), sidecar-less circuits reported (D18), and the ngspice result cache that
//!   `verify --all` uses (keyed by the deck's hash and the ngspice version).

use std::path::{Path, PathBuf};

use bs_engine::analysis::SimOptions;
use bs_engine::Circuit;
use serde::{Deserialize, Serialize};

use crate::compare::interp;
use crate::{fmt, AnalysisSpec, SignalResult};

// ---------------------------------------------------------------------------------------------------------------
// expect

/// One closed-form check of the sidecar's `expect` list.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Expect {
    /// Kind of the analysis it reads: "op", "tran", "dc", "ac" or "noise".
    pub analysis: String,
    /// Which analysis of that kind (0 = the first one in the sidecar).
    pub nth: usize,
    /// `V(OUT)`, `I(R1)`, `I(Q1.c)`; for noise `onoise`, `inoise`, `onoise_total`, `inoise_total`.
    pub signal: String,
    /// "" or "at" (the value at `at`; op: the value), "final", "min", "max", "mean", "rms", "pp", "cross" (the first x
    /// in the window where the signal crosses `level`, `edge` rise / fall / any), "count" (crossings of `level`),
    /// "freq", "period", "duty" (above `level`). AC: "db" (default), "mag", "phase" at the frequency `at`.
    pub measure: String,
    pub at: Option<f64>,
    pub from: Option<f64>,
    pub to: Option<f64>,
    pub level: Option<f64>,
    pub edge: String,
    /// The closed-form value; with `rel` (fraction) and / or `abs` (signal unit) as the tolerance.
    pub value: Option<f64>,
    pub rel: Option<f64>,
    pub abs: Option<f64>,
    /// Datasheet window instead of a value: pass when min <= measured <= max.
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// The closed form or the source of the number (shown in the report).
    pub formula: String,
    /// A known bug this check exposes (D07, W1-03): kept failing, named in the message.
    pub bug: String,
}

/// The engine's result of one analysis, for `expect`.
pub enum EngineRun {
    Op(bs_engine::types::OpResult),
    Waves(bs_engine::types::Waves),
    Ac(bs_engine::types::AcResult),
    Noise(bs_engine::noise::NoiseResult),
    Tf(bs_engine::tf::TfResult),
    Four(bs_engine::four::FourResult),
    Sens(bs_engine::sens::SensResult),
}

/// Run analysis `a` in the engine only.
pub fn run_engine(c: &Circuit, a: &AnalysisSpec, o: &SimOptions) -> Result<EngineRun, String> {
    use bs_engine::analysis;
    let txt = |d: Vec<bs_engine::Diag>| d.iter().filter(|x| x.is_error()).map(|x| format!("{}: {}", x.code, x.message)).collect::<Vec<_>>().join(" | ");
    match a {
        AnalysisSpec::Op { .. } => analysis::op_with(c, o).map(EngineRun::Op).map_err(txt),
        AnalysisSpec::Tran { stop, max_step, .. } => analysis::tran_with(c, *stop, *max_step, o).map(EngineRun::Waves).map_err(txt),
        AnalysisSpec::Dc { source, start, stop, step, .. } => analysis::dc_sweep_with(c, source, *start, *stop, *step, o).map(EngineRun::Waves).map_err(txt),
        AnalysisSpec::Ac { source, fstart, fstop, ppd, .. } => analysis::ac_with(c, source, *fstart, *fstop, *ppd, o).map(EngineRun::Ac).map_err(txt),
        AnalysisSpec::Noise { output, source, fstart, fstop, ppd, .. } => bs_engine::noise::noise(c, output, source, *fstart, *fstop, *ppd, o).map(EngineRun::Noise).map_err(txt),
        AnalysisSpec::Tf { source, output } => bs_engine::tf::tf(c, output, source, o).map(EngineRun::Tf).map_err(txt),
        AnalysisSpec::Four { freq, output, harmonics, grid, periods, settle, stop, max_step } => {
            let mut fo = bs_engine::fourier::FourOptions::at(*freq);
            fo.harmonics = *harmonics;
            fo.grid = *grid;
            fo.periods = *periods;
            fo.settle = *settle;
            bs_engine::four::four(c, output, &fo, *stop, *max_step, o).map(EngineRun::Four).map_err(txt)
        }
        AnalysisSpec::Sens { output, param } => bs_engine::sens::sens(c, output, param, o).map(EngineRun::Sens).map_err(txt),
    }
}

/// Operating-point values by series name: `V(net)`, `I(id)` for two-pin parts, `I(id.pin)` (the engine's pin name, as
/// in transient series) for every pin.
pub fn op_values(c: &Circuit, r: &bs_engine::types::OpResult) -> Vec<(String, f64, &'static str)> {
    let mut v = vec![];
    for n in 1..c.nets.len().min(r.node_v.len()) {
        v.push((format!("V({})", c.nets[n].name), r.node_v[n], "V"));
    }
    for (pi, p) in c.parts.iter().enumerate() {
        if p.kind == "gnd" || pi >= r.pin_i.len() {
            continue;
        }
        if p.pins.len() == 2 {
            v.push((format!("I({})", p.id), r.pin_i[pi][0], "A"));
        }
        for (k, i) in r.pin_i[pi].iter().enumerate() {
            v.push((format!("I({}.{})", p.id, bs_engine::params::pin_name_of(p, k)), *i, "A"));
        }
    }
    v
}

/// Time-weighted mean of y over [a, b] (trapezoids on the samples, interpolated at the ends).
fn window(x: &[f64], y: &[f64], a: f64, b: f64) -> (Vec<f64>, Vec<f64>) {
    let mut xs = vec![a];
    let mut ys = vec![interp(x, y, a)];
    for (xi, yi) in x.iter().zip(y) {
        if *xi > a && *xi < b {
            xs.push(*xi);
            ys.push(*yi);
        }
    }
    xs.push(b);
    ys.push(interp(x, y, b));
    (xs, ys)
}

/// Crossings of `level` in [a, b]: (x, rising).
fn crossings(x: &[f64], y: &[f64], a: f64, b: f64, level: f64) -> Vec<(f64, bool)> {
    let (xs, ys) = window(x, y, a, b);
    let mut out = vec![];
    for i in 1..xs.len() {
        let (y0, y1) = (ys[i - 1] - level, ys[i] - level);
        if (y0 < 0.0 && y1 >= 0.0) || (y0 > 0.0 && y1 <= 0.0) {
            let t = if y1 == y0 { xs[i] } else { xs[i - 1] + (xs[i] - xs[i - 1]) * (-y0) / (y1 - y0) };
            out.push((t, y1 > y0));
        }
    }
    out
}

/// Evaluate a measure on a sampled signal. Err = why it cannot be measured.
pub fn measure_xy(e: &Expect, x: &[f64], y: &[f64]) -> Result<f64, String> {
    if x.is_empty() {
        return Err("no samples".into());
    }
    let a = e.from.unwrap_or(x[0]);
    let b = e.to.unwrap_or(*x.last().unwrap());
    let (xs, ys) = window(x, y, a, b);
    let span = (b - a).max(f64::MIN_POSITIVE);
    let integ = |f: &dyn Fn(f64) -> f64| (1..xs.len()).map(|i| 0.5 * (f(ys[i]) + f(ys[i - 1])) * (xs[i] - xs[i - 1])).sum::<f64>();
    let lo = ys.iter().cloned().fold(f64::INFINITY, f64::min);
    let hi = ys.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    let level = e.level.unwrap_or(0.5 * (lo + hi));
    let edge_ok = |rising: bool| match e.edge.as_str() {
        "fall" => !rising,
        "any" | "either" => true,
        _ => rising,
    };
    match e.measure.as_str() {
        "" | "at" => match e.at {
            Some(t) => Ok(interp(x, y, t)),
            None => Ok(*y.last().unwrap()),
        },
        "final" => Ok(*y.last().unwrap()),
        "min" => Ok(lo),
        "max" => Ok(hi),
        "pp" => Ok(hi - lo),
        "mean" | "avg" => Ok(integ(&|v| v) / span),
        "rms" => Ok((integ(&|v| v * v) / span).sqrt()),
        "cross" => crossings(x, y, a, b, level).into_iter().find(|c| edge_ok(c.1)).map(|c| c.0).ok_or_else(|| format!("never crosses {level} in the window")),
        "count" => Ok(crossings(x, y, a, b, level).into_iter().filter(|c| edge_ok(c.1)).count() as f64),
        "freq" | "period" | "duty" => {
            let up: Vec<f64> = crossings(x, y, a, b, level).into_iter().filter(|c| c.1).map(|c| c.0).collect();
            if up.len() < 2 {
                return Err(format!("fewer than two rising crossings of {level} in the window"));
            }
            let per = (up[up.len() - 1] - up[0]) / (up.len() - 1) as f64;
            match e.measure.as_str() {
                "freq" => Ok(1.0 / per),
                "period" => Ok(per),
                _ => {
                    // time above the level over the whole periods between the first and last rising crossing
                    let (ws, wy) = window(x, y, up[0], up[up.len() - 1]);
                    let mut above = 0.0;
                    for i in 1..ws.len() {
                        let (y0, y1) = (wy[i - 1] - level, wy[i] - level);
                        let dt = ws[i] - ws[i - 1];
                        above += if y0 >= 0.0 && y1 >= 0.0 {
                            dt
                        } else if y0 < 0.0 && y1 < 0.0 {
                            0.0
                        } else {
                            dt * y0.max(y1) / (y0 - y1).abs()
                        };
                    }
                    Ok(above / (up[up.len() - 1] - up[0]))
                }
            }
        }
        m => Err(format!("unknown measure {m}")),
    }
}

/// The measured value of one expect on an engine result: (value, unit).
pub fn measure(c: &Circuit, e: &Expect, run: &EngineRun) -> Result<(f64, String), String> {
    match run {
        EngineRun::Op(r) => {
            let vals = op_values(c, r);
            vals.iter().find(|v| v.0 == e.signal).map(|v| (v.1, v.2.to_string())).ok_or_else(|| format!("bs-engine has no operating-point value {}", e.signal))
        }
        EngineRun::Waves(w) => {
            let s = w.get(&e.signal).ok_or_else(|| format!("bs-engine has no series {}", e.signal))?;
            let unit = match e.measure.as_str() {
                "freq" => "Hz",
                "period" | "cross" if w.x_name == "time" || w.x_name.is_empty() => "s",
                "duty" | "count" => "",
                _ if s.unit == "A" => "A",
                _ => "V",
            };
            Ok((measure_xy(e, &w.t, &s.values)?, unit.into()))
        }
        EngineRun::Ac(r) => {
            let s = r.get(&e.signal).ok_or_else(|| format!("bs-engine has no AC series {}", e.signal))?;
            let f = e.at.ok_or("an AC expect needs `at` (the frequency)")?;
            let lf: Vec<f64> = r.f.iter().map(|x| x.log10()).collect();
            let db = interp(&lf, &s.mag_db, f.log10());
            match e.measure.as_str() {
                "" | "db" | "at" => Ok((db, "dB".into())),
                "mag" => Ok((10f64.powf(db / 20.0), "".into())),
                "phase" => Ok((interp(&lf, &unwrap_deg(&s.phase_deg), f.log10()), "deg".into())),
                m => Err(format!("unknown AC measure {m}")),
            }
        }
        EngineRun::Noise(r) => match e.signal.as_str() {
            "onoise_total" => Ok((r.onoise_total, "V".into())),
            "inoise_total" => Ok((r.inoise_total, r.input_unit.clone())),
            "onoise" | "inoise" => {
                let f = e.at.ok_or("a noise density expect needs `at` (the frequency)")?;
                let lf: Vec<f64> = r.f.iter().map(|x| x.log10()).collect();
                let y = if e.signal == "onoise" { &r.onoise } else { &r.inoise };
                // densities vary as powers of f: interpolate log density on log f
                let ly: Vec<f64> = y.iter().map(|v| v.max(1e-300).log10()).collect();
                Ok((10f64.powf(interp(&lf, &ly, f.log10())), "V/rtHz".into()))
            }
            s => Err(format!("noise expects name onoise, inoise, onoise_total or inoise_total, not {s}")),
        },
        // the scalar analyses are compared with ngspice's own table; a closed-form expect reads a waveform or an op
        EngineRun::Tf(_) => Err("a tf result has no expect measure: its rows are compared with ngspice .tf".into()),
        EngineRun::Four(_) => Err("a four result has no expect measure: its rows are compared with ngspice's fourier table".into()),
        EngineRun::Sens(_) => Err("a sens result has no expect measure: its rows are compared with ngspice .sens".into()),
    }
}

fn unwrap_deg(ph: &[f64]) -> Vec<f64> {
    let mut out: Vec<f64> = Vec::with_capacity(ph.len());
    let mut off = 0.0;
    for (i, &p) in ph.iter().enumerate() {
        if i > 0 {
            let d = p + off - out[i - 1];
            if d > 180.0 {
                off -= 360.0;
            } else if d < -180.0 {
                off += 360.0;
            }
        }
        out.push(p + off);
    }
    out
}

/// Row label of an expect: `V(OUT) at 1 ms`, `V(Q) freq`.
pub fn expect_label(e: &Expect) -> String {
    let m = if e.measure.is_empty() { "at" } else { e.measure.as_str() };
    match (m, e.at) {
        ("at", Some(x)) | ("db", Some(x)) | ("mag", Some(x)) | ("phase", Some(x)) => format!("{} {m} {x:e} (closed form)", e.signal),
        ("at", None) => format!("{} (closed form)", e.signal),
        _ => format!("{} {m} (closed form)", e.signal),
    }
}

/// Judge one expect: the measured value against the closed form (or the datasheet window).
pub fn judge(e: &Expect, got: Result<(f64, String), String>) -> SignalResult {
    let name = expect_label(e);
    let bug = if e.bug.is_empty() { String::new() } else { format!(" [{}]", e.bug) };
    let (got, unit) = match got {
        Ok(v) => v,
        Err(why) => return SignalResult { name, detail: format!("cannot measure: {why}{bug}"), pass: false, max_abs: f64::NAN, reference: "expect".into(), diagnosis: e.bug.clone(), ..Default::default() },
    };
    let (pass, want, err, tol, detail);
    if e.min.is_some() || e.max.is_some() {
        let (lo, hi) = (e.min.unwrap_or(f64::NEG_INFINITY), e.max.unwrap_or(f64::INFINITY));
        pass = got >= lo && got <= hi;
        want = if lo.is_finite() && hi.is_finite() { 0.5 * (lo + hi) } else if lo.is_finite() { lo } else { hi };
        err = if pass { 0.0 } else { (got - lo).abs().min((got - hi).abs()) };
        tol = (hi - lo).abs() / 2.0;
        detail = format!("ours {} vs window {} .. {} ({}){bug}", fmt(got, &unit), fmt(lo, &unit), fmt(hi, &unit), e.formula);
    } else {
        let Some(v) = e.value else {
            return SignalResult { name, detail: format!("the expect has neither value nor min / max{bug}"), pass: false, max_abs: f64::NAN, reference: "expect".into(), ..Default::default() };
        };
        want = v;
        err = (got - v).abs();
        tol = e.abs.unwrap_or(0.0).max(e.rel.unwrap_or(if e.abs.is_some() { 0.0 } else { 1e-3 }) * v.abs());
        pass = got.is_finite() && err <= tol;
        detail = format!(
            "ours {} vs closed form {} = {} (|err| {}, rel {:.2e}); tolerance {}{bug}",
            fmt(got, &unit),
            if e.formula.is_empty() { "value" } else { e.formula.as_str() },
            fmt(v, &unit),
            fmt(err, &unit),
            err / v.abs().max(f64::MIN_POSITIVE),
            fmt(tol, &unit)
        );
    }
    SignalResult {
        name,
        unit,
        max_abs: err,
        secondary: err / want.abs().max(f64::MIN_POSITIVE),
        rms: err,
        at: e.at.unwrap_or(0.0),
        ours_at: got,
        ref_at: want,
        tol,
        detail,
        pass,
        diagnosis: e.bug.clone(),
        reference: "expect".into(),
        plot: None,
        steady: None,
    }
}

/// Every expect of analysis `a` (the `nth` of its kind), judged on `run`.
pub fn expects_for(c: &Circuit, all: &[Expect], kind: &str, nth: usize, run: &Result<EngineRun, String>) -> Vec<SignalResult> {
    all.iter()
        .filter(|e| e.analysis.eq_ignore_ascii_case(kind) && e.nth == nth)
        .map(|e| {
            let got = match run {
                Ok(r) => measure(c, e, r),
                Err(why) => Err(format!("bs-engine {kind} failed: {why}")),
            };
            judge(e, got)
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------------------------
// reference netlist and element-less nets

/// The circuit body of a hand-written reference netlist: without `.end`, analysis cards and `.options` (verify adds its
/// own, as for the export).
pub fn reference_body(text: &str) -> String {
    let mut out = String::new();
    for l in text.lines() {
        let w = l.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
        if matches!(w.as_str(), ".end" | ".op" | ".tran" | ".ac" | ".dc" | ".noise" | ".options" | ".option" | ".tf" | ".pz") {
            continue;
        }
        out.push_str(l);
        out.push('\n');
    }
    out
}

/// Parts the exporter left out of a deck (`* U1 (vswitch) on ...: approximate-class model, not exported`), as `U1
/// (vswitch)`; parts with no physics (connectors, test points, net ties) do not count.
pub fn not_exported(deck: &str) -> Vec<String> {
    const PASSIVE: &[&str] = &["conn", "tp", "mhole", "fiducial", "net_tie", "probe", "label", "jumper"];
    deck.lines()
        .filter(|l| l.starts_with("* ") && l.trim_end().ends_with("approximate-class model, not exported"))
        .filter_map(|l| {
            let rest = &l[2..];
            let (id, tail) = rest.split_once(" (")?;
            let kind = tail.split_once(')')?.0;
            (!PASSIVE.contains(&kind)).then(|| format!("{id} ({kind})"))
        })
        .collect()
}

/// Node names (lower case) used by the element lines of a deck (inside subcircuit definitions too).
pub fn deck_nodes(deck: &str) -> std::collections::HashSet<String> {
    let mut s = std::collections::HashSet::new();
    for l in deck.lines() {
        let t = l.trim();
        if t.is_empty() || t.starts_with('*') || t.starts_with('.') || t.starts_with('+') {
            continue;
        }
        for tok in t.split_whitespace().skip(1) {
            let tok = tok.trim_matches(|c| c == '(' || c == ')' || c == ',');
            if tok.contains('=') {
                break;
            }
            s.insert(tok.to_ascii_lowercase());
        }
    }
    s
}

/// A default signal `V(NET)` that ngspice has no vector for and whose net no element of the deck touches: an
/// element-less net (the export leaves out a pin that has no physics, an open op-amp null pin), not compared (D25).
pub fn elementless(ng_vec: &str, nodes: &std::collections::HashSet<String>) -> bool {
    let Some(n) = ng_vec.strip_prefix("V(").and_then(|s| s.strip_suffix(')')) else { return false };
    !nodes.contains(&n.to_ascii_lowercase())
}

// ---------------------------------------------------------------------------------------------------------------
// ngspice noise

/// ngspice `.noise` on a full deck (verify's `deck` with the cards): (f, onoise density, onoise total).
pub fn ng_noise(deck: &str) -> Result<(Vec<f64>, Vec<f64>, f64), String> {
    let ng = bs_ngspice::NgSpice::get(None).map_err(|e| e.message)?;
    let mut s = ng.session();
    let lines: Vec<&str> = deck.lines().collect();
    s.load_netlist(&lines).map_err(|e| e.message)?;
    s.run().map_err(|e| e.message)?;
    let tot = s.current_plot();
    let k: usize = tot.trim_start_matches(|c: char| c.is_ascii_alphabetic()).parse().unwrap_or(2);
    let spec = format!("noise{}", k.saturating_sub(1));
    let get = |plot: &str, n: &str| s.vector_complex(&format!("{plot}.{n}")).map(|v| v.into_iter().map(|(re, _)| re).collect::<Vec<f64>>()).map_err(|e| e.message);
    let f = get(&spec, "frequency")?;
    let on = get(&spec, "onoise_spectrum")?;
    let total = get(&tot, "onoise_total").ok().and_then(|v| v.first().copied()).unwrap_or(f64::NAN);
    let _ = s.command("destroy all");
    Ok((f, on, total))
}

// ---------------------------------------------------------------------------------------------------------------
// threads and memory (D17)

/// Free physical memory in bytes (None where it cannot be read).
pub fn free_memory() -> Option<u64> {
    #[cfg(windows)]
    {
        #[repr(C)]
        struct MemStatus {
            len: u32,
            load: u32,
            total_phys: u64,
            avail_phys: u64,
            total_page: u64,
            avail_page: u64,
            total_virt: u64,
            avail_virt: u64,
            avail_ext: u64,
        }
        extern "system" {
            fn GlobalMemoryStatusEx(m: *mut MemStatus) -> i32;
        }
        let mut m = MemStatus { len: std::mem::size_of::<MemStatus>() as u32, load: 0, total_phys: 0, avail_phys: 0, total_page: 0, avail_page: 0, total_virt: 0, avail_virt: 0, avail_ext: 0 };
        if unsafe { GlobalMemoryStatusEx(&mut m) } != 0 {
            return Some(m.avail_phys);
        }
        None
    }
    #[cfg(target_os = "linux")]
    {
        let t = std::fs::read_to_string("/proc/meminfo").ok()?;
        let l = t.lines().find(|l| l.starts_with("MemAvailable:"))?;
        let kb: u64 = l.split_whitespace().nth(1)?.parse().ok()?;
        Some(kb * 1024)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        None
    }
}

/// Most verify threads on Auto: more give no speed (ngspice runs one at a time per process, the rest in worker
/// processes) and each one holds an ngspice and its plots.
pub const MAX_AUTO_THREADS: usize = 6;
/// Free memory kept for the rest of the machine, and asked per verify thread.
pub const MEM_BASE: u64 = 512 << 20;
pub const MEM_PER_THREAD: u64 = 256 << 20;

/// Threads for a verify run of `jobs` circuits: `want` threads (the setting), capped at [`MAX_AUTO_THREADS`] when it is
/// Auto (`explicit` false), then lowered to what the free memory holds. Returns the count and a line to print when the
/// count was lowered for memory or the memory is short even for one thread.
pub fn plan_threads(want: usize, explicit: bool, jobs: usize, free: Option<u64>) -> (usize, Option<String>) {
    let mut n = want.max(1).min(jobs.max(1));
    if !explicit {
        n = n.min(MAX_AUTO_THREADS);
    }
    let Some(free) = free else { return (n, None) };
    let gb = |b: u64| b as f64 / (1u64 << 30) as f64;
    let fits = (free.saturating_sub(MEM_BASE) / MEM_PER_THREAD) as usize;
    if fits == 0 {
        return (
            1,
            Some(format!(
                "Free memory is {:.2} GB, below the {:.1} GB verify needs for one thread. ngspice may refuse circuits for memory (the table reports them as RAM short). Close programs and run again.",
                gb(free),
                gb(MEM_BASE + MEM_PER_THREAD)
            )),
        );
    }
    if fits < n {
        return (fits, Some(format!("Free memory is {:.2} GB: verify runs on {fits} thread{} instead of {n} so ngspice does not run out of memory.", gb(free), if fits == 1 { "" } else { "s" })));
    }
    (n, None)
}

/// ngspice refused a run for lack of memory ("memory required ... more than the memory available").
pub fn is_memory_error(msg: &str) -> bool {
    let l = msg.to_ascii_lowercase();
    l.contains("memory available") || l.contains("memory required") || l.contains("out of memory")
}

/// The message for an ngspice memory refusal: the machine, not the circuit.
pub fn memory_message(ng_msg: &str) -> String {
    let free = free_memory().map(|b| format!("{:.2} GB", b as f64 / (1u64 << 30) as f64)).unwrap_or_else(|| "unknown".into());
    format!("RAM short: ngspice refused the run for lack of free memory (free now {free}). This is the machine, not the circuit: close programs or run with --threads 1. ngspice said: {ng_msg}")
}

// ---------------------------------------------------------------------------------------------------------------
// circuits without a sidecar (D18)

/// What a `.bsc` without a sidecar in a verify folder is.
#[derive(Clone, Debug, PartialEq)]
pub enum Orphan {
    /// A sheet another circuit of the folder uses: verified through its parent.
    ChildSheet,
    /// A circuit with vendor subckt parts: compared by `verify --all` (APPROX), reported as SKIP here.
    Vendor,
    /// Anything else: an error (a circuit nobody checks).
    Missing,
}

/// Every `.bsc` under `dir` without a `.verify.json`, classified.
pub fn sidecar_less(dir: &Path) -> Vec<(PathBuf, Orphan)> {
    let all = crate::collect_all(dir);
    let mut sheets: Vec<PathBuf> = vec![];
    for f in &all {
        let Ok(t) = std::fs::read_to_string(f) else { continue };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&t) else { continue };
        if let Some(arr) = v.get("sheets").and_then(|s| s.as_array()) {
            for s in arr {
                if let Some(file) = s.get("file").and_then(|x| x.as_str()) {
                    if let Some(parent) = f.parent() {
                        sheets.push(norm(&parent.join(file)));
                    }
                }
            }
        }
    }
    let mut out = vec![];
    for f in all {
        if crate::spec_path(&f).exists() {
            continue;
        }
        let kind = if sheets.contains(&norm(&f)) {
            Orphan::ChildSheet
        } else if std::fs::read_to_string(&f)
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .and_then(|v| v.get("parts").and_then(|p| p.as_array()).map(|ps| ps.iter().any(|p| p.get("type").and_then(|t| t.as_str()) == Some("subckt") && p.pointer("/p/model").and_then(|m| m.as_str()).map(|m| !m.trim().is_empty()).unwrap_or(false))))
            .unwrap_or(false)
        {
            Orphan::Vendor
        } else {
            Orphan::Missing
        };
        out.push((f, kind));
    }
    out
}

fn norm(p: &Path) -> PathBuf {
    let s = p.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
    let mut parts: Vec<&str> = vec![];
    for c in s.split('/') {
        match c {
            "." | "" if !parts.is_empty() => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(c),
        }
    }
    PathBuf::from(parts.join("/"))
}

/// Result rows for the sidecar-less circuits of a folder run: an error for each one nobody checks, a SKIP for vendor
/// circuits; child sheets give no row.
pub fn orphan_results(dir: &Path) -> Vec<crate::CircuitResult> {
    sidecar_less(dir)
        .into_iter()
        .filter_map(|(f, k)| {
            let file = f.to_string_lossy().replace('\\', "/");
            let name = f.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            match k {
                Orphan::ChildSheet => None,
                Orphan::Vendor => Some(crate::CircuitResult { file, name, skipped: Some("vendor subckt circuit without a .verify.json: compared only by verify --all (APPROX against the vendor model)".into()), ..Default::default() }),
                Orphan::Missing => Some(crate::CircuitResult {
                    file,
                    name: name.clone(),
                    error: Some(format!("{name}.bsc has no {name}.verify.json: nothing checks this circuit. Add the sidecar (docs/VERIFICATION.md) or move the file out of the suite (D18).")),
                    ..Default::default()
                }),
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------------------------
// ngspice result cache (verify --all)

static CACHE: std::sync::RwLock<Option<PathBuf>> = std::sync::RwLock::new(None);
static HITS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static STORED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// (cache hits, runs stored) of this process.
pub fn cache_stats() -> (usize, usize) {
    use std::sync::atomic::Ordering::Relaxed;
    (HITS.load(Relaxed), STORED.load(Relaxed))
}
static NG_VERSION: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Turn the ngspice result cache on (a folder) or off. `bspice verify --all --cache <dir>` (or BSPICE_VERIFY_CACHE) turns it on.
pub fn set_cache(dir: Option<PathBuf>) {
    if let Some(d) = &dir {
        let _ = std::fs::create_dir_all(d);
    }
    *CACHE.write().unwrap_or_else(|e| e.into_inner()) = dir;
}

pub fn cache_dir() -> Option<PathBuf> {
    CACHE.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The default cache folder: `BSPICE_VERIFY_CACHE`, else `<temp>/bspice-verify-cache`.
pub fn default_cache_dir() -> PathBuf {
    std::env::var_os("BSPICE_VERIFY_CACHE").map(PathBuf::from).unwrap_or_else(|| std::env::temp_dir().join("bspice-verify-cache"))
}

fn fnv(seed: u64, data: &[u8]) -> u64 {
    let mut h = seed;
    for b in data {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// Cache key of a deck: 128-bit FNV-1a of the deck text, the ngspice version, and the size and time of every file an
/// `.include` / `.lib` line names (a changed model file is a new key).
pub fn cache_key(deck: &str, version: &str) -> String {
    let mut data = deck.as_bytes().to_vec();
    data.push(0);
    data.extend_from_slice(version.as_bytes());
    for l in deck.lines() {
        let t = l.trim();
        let low = t.to_ascii_lowercase();
        if low.starts_with(".include") || low.starts_with(".lib") || low.starts_with(".inc") {
            if let Some(p) = t.split_whitespace().nth(1) {
                let p = p.trim_matches(|c| c == '"' || c == '\'');
                if let Ok(m) = std::fs::metadata(p) {
                    data.extend_from_slice(format!("|{p}|{}|{:?}", m.len(), m.modified().ok()).as_bytes());
                }
            }
        }
    }
    format!("{:016x}{:016x}", fnv(0xcbf2_9ce4_8422_2325, &data), fnv(0x6c62_272e_07bb_0142, &data))
}

fn ng_version() -> &'static str {
    NG_VERSION.get_or_init(|| crate::versions().1)
}

/// `bs_ngspice::run_ngspice(deck, None)` through the cache when it is on: a hit is read back, a successful run is
/// stored (failures are not, so a fixed problem is seen at once).
pub fn run_ngspice_cached(deck: &str) -> Result<bs_ngspice::NgWaves, bs_ngspice::NgError> {
    let Some(dir) = cache_dir() else { return bs_ngspice::run_ngspice(deck, None) };
    let key = cache_key(deck, ng_version());
    let path = dir.join(format!("{key}.json"));
    if let Some(w) = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str::<bs_ngspice::NgWaves>(&t).ok()) {
        HITS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        return Ok(w);
    }
    let r = bs_ngspice::run_ngspice(deck, None);
    if let Ok(w) = &r {
        if let Ok(t) = serde_json::to_string(w) {
            // a fresh staging file per write: parallel suite threads may store the same key, and it is renamed over `path` whole
            let stored = tempfile::Builder::new()
                .prefix(&format!(".{key}."))
                .suffix(".tmp")
                .tempfile_in(&dir)
                .is_ok_and(|mut tmp| std::io::Write::write_all(tmp.as_file_mut(), t.as_bytes()).is_ok() && tmp.persist(&path).is_ok());
            if stored {
                STORED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn divider() -> Circuit {
        let t = r#"{"bsc":1,"name":"div","parts":[
            {"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":10}},
            {"id":"R1","type":"res","pins":[[0,0],[4,0]],"p":{"r":1000}},
            {"id":"R2","type":"res","pins":[[4,0],[4,4]],"p":{"r":3000}},
            {"id":"G1","type":"gnd","pins":[[0,4]]}],
            "wires":[[0,4,4,4]],"labels":[{"name":"IN","at":[0,0]},{"name":"OUT","at":[4,0]}],"probes":[]}"#;
        bs_engine::load(t).unwrap()
    }

    fn rc() -> Circuit {
        let t = r#"{"bsc":1,"name":"rc","parts":[
            {"id":"V1","type":"vpulse","pins":[[0,0],[0,4]],"p":{"v1":0,"v2":1,"delay":0,"rise":1e-9,"fall":1e-9,"width":1,"period":2}},
            {"id":"R1","type":"res","pins":[[0,0],[4,0]],"p":{"r":1000}},
            {"id":"C1","type":"cap","pins":[[4,0],[4,4]],"p":{"c":1e-6}},
            {"id":"G1","type":"gnd","pins":[[0,4]]}],
            "wires":[[0,4,4,4]],"labels":[{"name":"OUT","at":[4,0]}],"probes":[]}"#;
        bs_engine::load(t).unwrap()
    }

    fn ex(analysis: &str, signal: &str, value: f64) -> Expect {
        Expect { analysis: analysis.into(), signal: signal.into(), value: Some(value), rel: Some(1e-6), ..Default::default() }
    }

    /// An op expect passes on the closed form and fails on a wrong number; currents by id and by pin.
    #[test]
    fn op_expect_passes_on_the_closed_form_and_fails_off_it() {
        let c = divider();
        let o = SimOptions::default();
        let run = run_engine(&c, &AnalysisSpec::Op { signals: vec![] }, &o);
        let es = vec![ex("op", "V(OUT)", 7.5), ex("op", "V(OUT)", 7.6), ex("op", "I(R1)", 2.5e-3), ex("op", "I(V1)", -2.5e-3), ex("op", "V(NOPE)", 1.0)];
        let r = expects_for(&c, &es, "op", 0, &run);
        assert_eq!(r.len(), 5);
        assert!(r[0].pass, "{}", r[0].detail);
        assert!(!r[1].pass);
        assert!(r[2].pass, "{}", r[2].detail);
        assert!(r[3].pass, "{}", r[3].detail);
        assert!(!r[4].pass && r[4].detail.contains("no operating-point value"));
        assert_eq!(r[0].reference, "expect");
    }

    /// Transient measures on an RC step: value at tau, the 50 % crossing at RC ln 2, the final value.
    #[test]
    fn tran_measures_on_an_rc_step() {
        let c = rc();
        let o = SimOptions::default();
        let run = run_engine(&c, &AnalysisSpec::Tran { stop: 5e-3, max_step: 1e-6, signals: vec![] }, &o);
        let tau = 1e-3;
        let mut e1 = ex("tran", "V(OUT)", 1.0 - (-1f64).exp());
        e1.at = Some(tau);
        e1.rel = Some(1e-3);
        let mut e2 = ex("tran", "V(OUT)", tau * 2f64.ln());
        e2.measure = "cross".into();
        e2.level = Some(0.5);
        e2.rel = Some(1e-3);
        let mut e3 = ex("tran", "V(OUT)", 1.0 - (-5f64).exp());
        e3.measure = "final".into();
        e3.rel = Some(1e-3);
        let mut bad = e1.clone();
        bad.value = Some(0.7);
        let r = expects_for(&c, &[e1, e2, e3, bad], "tran", 0, &run);
        assert!(r[0].pass && r[1].pass && r[2].pass, "{:?}", r.iter().map(|x| &x.detail).collect::<Vec<_>>());
        assert!(!r[3].pass);
    }

    /// freq / duty / count / mean / rms on a sampled square wave; min / max windows.
    #[test]
    fn measures_on_a_square_wave() {
        let x: Vec<f64> = (0..=4000).map(|i| i as f64 * 1e-6).collect();
        let y: Vec<f64> = x.iter().map(|t| if (t * 1000.0).fract() < 0.25 { 1.0 } else { 0.0 }).collect();
        let m = |measure: &str| measure_xy(&Expect { measure: measure.into(), level: Some(0.5), from: Some(0.0005), to: Some(0.0035), ..Default::default() }, &x, &y).unwrap();
        assert!((m("freq") - 1000.0).abs() < 1.0, "{}", m("freq"));
        assert!((m("duty") - 0.25).abs() < 0.01, "{}", m("duty"));
        assert_eq!(m("count"), 3.0);
        assert!((m("mean") - 0.25).abs() < 0.01);
        assert!((m("rms") - 0.5).abs() < 0.01);
        let w = Expect { min: Some(0.9), max: Some(1.1), ..Default::default() };
        assert!(judge(&w, Ok((1.0, "V".into()))).pass);
        assert!(!judge(&w, Ok((1.2, "V".into()))).pass);
        let b = Expect { value: Some(1.0), bug: "D07".into(), ..Default::default() };
        let r = judge(&b, Ok((2.0, "V".into())));
        assert!(!r.pass && r.detail.contains("[D07]"), "{}", r.detail);
    }

    /// AC expects at a frequency: an RC low-pass is -3.0103 dB and -45 deg at its corner.
    #[test]
    fn ac_expect_at_the_corner() {
        let mut c = rc();
        c.parts[0].kind = "vsin".into();
        let c = bs_engine::load(&serde_json::to_string(&c.file).unwrap()).unwrap_or(c);
        let fc = 1.0 / (2.0 * std::f64::consts::PI * 1e-3);
        let run = run_engine(&c, &AnalysisSpec::Ac { source: "V1".into(), fstart: 1.0, fstop: 1e5, ppd: 50, signals: vec![] }, &SimOptions::default());
        let mut e = ex("ac", "V(OUT)", -10.0 * 2f64.log10());
        e.at = Some(fc);
        e.rel = None;
        e.abs = Some(0.01);
        let mut p = e.clone();
        p.measure = "phase".into();
        p.value = Some(-45.0);
        p.abs = Some(0.1);
        let r = expects_for(&c, &[e, p], "ac", 0, &run);
        assert!(r[0].pass && r[1].pass, "{} / {}", r[0].detail, r[1].detail);
    }

    /// Noise expect: a 1k || 3k divider output is the thermal noise of 750 ohm, sqrt(4 k T R).
    #[test]
    fn noise_expect_is_the_thermal_noise_of_the_parallel_resistance() {
        let c = divider();
        let run = run_engine(&c, &AnalysisSpec::Noise { output: "V(OUT)".into(), source: "V1".into(), fstart: 10.0, fstop: 1e5, ppd: 5, signals: vec![] }, &SimOptions::default());
        let k: f64 = 1.380649e-23;
        let t: f64 = 300.15;
        let want = (4.0 * k * t * 750.0).sqrt();
        let mut e = ex("noise", "onoise", want);
        e.at = Some(1000.0);
        e.rel = Some(2e-3);
        let r = expects_for(&c, &[e], "noise", 0, &run);
        assert!(r[0].pass, "{}", r[0].detail);
    }

    /// Element-less nets: a node no element line uses is dropped, a used one is kept; reference bodies lose their cards.
    #[test]
    fn elementless_nets_and_reference_bodies() {
        let deck = "* t\nV1 in 0 dc 1\nR1 in out 1k\n.subckt foo a b\nR9 a inner 1\n.ends\nX1 out 0 foo\n.op\n.end\n";
        let n = deck_nodes(deck);
        assert!(!elementless("V(OUT)", &n));
        assert!(!elementless("V(INNER)", &n));
        assert!(elementless("V(N1)", &n));
        assert!(!elementless("I(V1)", &n));
        let b = reference_body("* hand\nV1 in 0 1\n.options reltol=1e-3\n.op\n.tran 1u 1m\n.end\n");
        assert_eq!(b, "* hand\nV1 in 0 1\n");
    }

    /// D19: a part the exporter leaves out makes the ngspice comparison a SKIP that says so; the expect reference runs it.
    /// Without that part the same circuit is compared: its panel switch goes to ngspice as a resistor.
    #[test]
    fn unexported_parts_skip_the_ngspice_comparison() {
        bs_ngspice::require_ngspice!();
        let deck = "* x
* U1 (relay) on a b c d: approximate-class model, not exported
* J1 (conn) on a: approximate-class model, not exported
R1 a 0 1k
";
        assert_eq!(not_exported(deck), vec!["U1 (relay)".to_string()]);
        let motor = r#"{"id":"M1","type":"dcmotor","pins":[[0,0],[0,4]],"p":{}},"#;
        let t = r#"{"bsc":1,"name":"vs","parts":[MOTOR
            {"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":5}},
            {"id":"S1","type":"sw","pins":[[0,0],[4,0]],"p":{"state":1,"ron":0.05}},
            {"id":"R1","type":"res","pins":[[4,0],[4,4]],"p":{"r":1000}},
            {"id":"G1","type":"gnd","pins":[[0,4]]},{"id":"G2","type":"gnd","pins":[[4,4]]}],
            "wires":[],"labels":[{"name":"OUT","at":[4,0]}],"probes":[]}"#;
        let c = bs_engine::load(&t.replace("MOTOR", motor)).unwrap();
        assert!(bs_engine::export::to_spice(&c).contains("* M1 (dcmotor) on N_0_0 0: approximate-class model, not exported"));
        let r = crate::verify_circuit(c.clone(), &spec(r#"{"analyses":[{"type":"op"}]}"#), "vs");
        let why = r.skipped.as_deref().unwrap_or("");
        assert!(why.contains("M1 (dcmotor)") && !why.contains("S1"), "{:?} {:?}", r.skipped, r.error);
        // the motor sits across the source, so OUT is 5 V x 1000 / 1000.05 with and without it
        let alone = bs_engine::load(&t.replace("MOTOR", "")).unwrap();
        let r = crate::verify_circuit(alone.clone(), &spec(r#"{"analyses":[{"type":"op"}]}"#), "vs");
        let out = r.analyses.first().and_then(|a| a.signals.iter().find(|s| s.name.eq_ignore_ascii_case("V(OUT)")));
        assert!(r.pass && r.skipped.is_none() && out.is_some_and(|s| s.pass && s.reference != "expect"), "{:?} {:?}", r.skipped, r.error);
        let op = bs_engine::analysis::op(&alone).unwrap();
        let v = op.node_v[op.net_names.iter().position(|n| n == "OUT").unwrap()];
        assert!((v - 5.0 * 1000.0 / 1000.05).abs() < 5e-8, "{v}");
        let r = crate::verify_circuit(c, &spec(r#"{"reference":"expect","analyses":[{"type":"op"}],"expect":[{"analysis":"op","signal":"V(OUT)","value":4.99975,"rel":1e-5}]}"#), "vs");
        assert!(r.pass, "{:?}", r.analyses[0].signals.iter().map(|s| &s.detail).collect::<Vec<_>>());
    }

    /// A circuit kept failing for a known bug names the bug in its failing rows.
    #[test]
    fn a_known_bug_is_named_in_the_failing_rows() {
        let sp = spec(r#"{"reference":"expect","bug":"D99","analyses":[{"type":"op"}],"expect":[{"analysis":"op","signal":"V(OUT)","value":1.0}]}"#);
        let r = crate::verify_circuit(divider(), &sp, "div");
        assert!(!r.pass && r.analyses[0].signals[0].detail.ends_with("[D99]"), "{}", r.analyses[0].signals[0].detail);
        assert_eq!(crate::bug_tag(&r.analyses[0].signals[0].detail), Some("[D99]"));
        assert!(crate::text_table(&[r], true).contains("FAIL [D99]"));
        assert_eq!(crate::bug_tag("tolerance 1 mV (0.1 % of range)"), None);
    }

    /// Threads: Auto is capped at 6, an explicit count is kept, short memory lowers it and says why.
    #[test]
    fn thread_plan_caps_auto_and_follows_free_memory() {
        let gb = 1u64 << 30;
        assert_eq!(plan_threads(23, false, 500, Some(64 * gb)), (6, None));
        assert_eq!(plan_threads(12, true, 500, Some(64 * gb)), (12, None));
        assert_eq!(plan_threads(23, false, 3, Some(64 * gb)).0, 3);
        assert_eq!(plan_threads(23, false, 500, None), (6, None));
        let free = gb * 27 / 10;
        let (n, why) = plan_threads(20, true, 500, Some(free));
        assert_eq!(n as u64, (free - MEM_BASE) / MEM_PER_THREAD);
        assert!(n < 20);
        assert!(why.unwrap().contains("instead of 20"));
        let (n, why) = plan_threads(4, false, 500, Some(MEM_BASE + MEM_PER_THREAD / 2));
        assert_eq!(n, 1);
        assert!(why.unwrap().contains("below"));
        assert!(is_memory_error("memory required (6.4087 MB) for this analysis is more than the memory available (2.3555 MB)"));
        assert!(!is_memory_error("Timestep too small"));
        assert!(memory_message("x").starts_with("RAM short"));
    }

    /// D18: a sidecar-less circuit is an error row, a child sheet gives no row, a vendor circuit is a SKIP row.
    #[test]
    fn sidecar_less_circuits_are_reported() {
        let d = std::env::temp_dir().join(format!("bsv-orphans-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("sub")).unwrap();
        let empty = r#"{"bsc":1,"name":"x","parts":[],"wires":[],"labels":[],"probes":[]}"#;
        std::fs::write(d.join("ok.bsc"), empty).unwrap();
        std::fs::write(d.join("ok.verify.json"), r#"{"analyses":[{"type":"op"}]}"#).unwrap();
        std::fs::write(d.join("lonely.bsc"), empty).unwrap();
        std::fs::write(d.join("sub/parent.bsc"), r#"{"bsc":1,"name":"p","parts":[],"wires":[],"labels":[],"probes":[],"sheets":[{"id":"S1","file":"child.bsc"}]}"#).unwrap();
        std::fs::write(d.join("sub/parent.verify.json"), r#"{"analyses":[{"type":"op"}]}"#).unwrap();
        std::fs::write(d.join("sub/child.bsc"), empty).unwrap();
        std::fs::write(d.join("vend.bsc"), r#"{"bsc":1,"name":"v","parts":[{"id":"U1","type":"subckt","pins":[[0,0]],"p":{"model":"LM358/NS"}}],"wires":[],"labels":[],"probes":[]}"#).unwrap();
        let r = orphan_results(&d);
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(r.len(), 2, "{:?}", r.iter().map(|x| &x.file).collect::<Vec<_>>());
        let lonely = r.iter().find(|x| x.file.ends_with("lonely.bsc")).unwrap();
        assert!(lonely.error.as_deref().unwrap().contains("has no lonely.verify.json") && !lonely.pass);
        let v = r.iter().find(|x| x.file.ends_with("vend.bsc")).unwrap();
        assert!(v.skipped.is_some() && v.error.is_none());
    }

    fn spec(t: &str) -> crate::Spec {
        serde_json::from_str(t).unwrap()
    }

    /// `"reference": "expect"`: no ngspice run, the closed forms are the checks; a wrong one fails the circuit.
    #[test]
    fn expect_only_circuit_passes_and_fails_on_its_closed_forms() {
        let good = spec(r#"{"reference":"expect","analyses":[{"type":"op"},{"type":"dc","source":"V1","start":0,"stop":10,"step":1}],
            "expect":[{"analysis":"op","signal":"V(OUT)","value":7.5,"rel":1e-9},{"analysis":"dc","signal":"V(OUT)","at":4,"value":3.0,"rel":1e-9}]}"#);
        let r = crate::verify_circuit(divider(), &good, "div");
        assert!(r.pass, "{:?}", r.analyses.iter().map(|a| (&a.error, a.signals.iter().map(|s| &s.detail).collect::<Vec<_>>())).collect::<Vec<_>>());
        assert_eq!(r.analyses.len(), 2);
        assert_eq!(r.analyses[0].ng_points, 0, "ngspice must not run");
        let bad = spec(r#"{"reference":"expect","analyses":[{"type":"op"},{"type":"dc","source":"V1","start":0,"stop":10,"step":1}],
            "expect":[{"analysis":"op","signal":"V(OUT)","value":7.0,"rel":1e-3,"bug":"W1-99"}]}"#);
        let r = crate::verify_circuit(divider(), &bad, "div");
        assert!(!r.pass);
        assert!(r.analyses[0].signals[0].detail.contains("W1-99"));
        assert!(r.analyses[1].error.as_deref().unwrap_or("").contains("no expect check"), "an analysis nothing reads is an error");
    }

    /// `referenceNetlist`: a hand-written netlist is the reference; it is compared by net name, and a wrong one fails.
    #[test]
    fn reference_netlist_is_the_reference() {
        bs_ngspice::require_ngspice!();
        let mut sp = spec(r#"{"reference":"netlist","referenceNetlist":"x.cir","analyses":[{"type":"op","signals":["V(OUT)","V(IN)"]},{"type":"dc","source":"V1","start":0,"stop":10,"step":2,"signals":["V(OUT)"]}]}"#);
        sp.reference_text = Some("* hand
V1 in 0 dc 10
RA in out 1k
RB out 0 3k
.op
.end
".into());
        let r = crate::verify_circuit(divider(), &sp, "div");
        assert!(r.pass, "{:?}", r.analyses.iter().map(|a| (&a.error, a.signals.iter().map(|s| &s.detail).collect::<Vec<_>>())).collect::<Vec<_>>());
        assert!(r.netlist.contains("RA in out 1k"));
        sp.reference_text = Some("V1 in 0 dc 10
RA in out 1k
RB out 0 2k
".into());
        let r = crate::verify_circuit(divider(), &sp, "div");
        assert!(!r.pass, "a different reference must fail");
        let mut none = sp.clone();
        none.reference_text = None;
        assert!(crate::verify_circuit(divider(), &none, "div").error.is_some());
    }

    /// Noise against ngspice `.noise` through the export, with an expect on the same analysis.
    #[test]
    fn noise_analysis_against_ngspice() {
        bs_ngspice::require_ngspice!();
        let want = (4.0f64 * 1.380649e-23 * 300.15 * 750.0).sqrt();
        let sp = spec(&format!(r#"{{"analyses":[{{"type":"noise","output":"V(OUT)","source":"V1","fstart":10,"fstop":1e5,"ppd":5}}],
            "expect":[{{"analysis":"noise","signal":"onoise","at":1000,"value":{want},"rel":2e-3}}]}}"#));
        let r = crate::verify_circuit(divider(), &sp, "div");
        let a = &r.analyses[0];
        assert!(r.pass, "{:?} {:?}", a.error, a.signals.iter().map(|s| &s.detail).collect::<Vec<_>>());
        assert_eq!(a.signals.len(), 3, "density, total, expect");
        assert!(a.ng_points > 0);
    }

    /// The cache stores a successful run and reads it back for the same deck; another deck is a miss.
    #[test]
    fn cache_reads_back_the_same_deck() {
        bs_ngspice::require_ngspice!();
        let d = std::env::temp_dir().join(format!("bsv-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        set_cache(Some(d.clone()));
        let deck = "* cache test 7f3a
V1 a 0 dc 3
R1 a b 1k
R2 b 0 2k
.op
.end
";
        let (h0, s0) = cache_stats();
        let a = run_ngspice_cached(deck).unwrap();
        let b = run_ngspice_cached(deck).unwrap();
        let (h1, s1) = cache_stats();
        set_cache(None);
        let files = std::fs::read_dir(&d).map(|r| r.count()).unwrap_or(0);
        let _ = std::fs::remove_dir_all(&d);
        assert!(s1 > s0 && h1 > h0, "stored {s0} -> {s1}, hits {h0} -> {h1}");
        assert!(files >= 1);
        assert_eq!(a.get("V(B)").unwrap().values, b.get("V(B)").unwrap().values);
        assert!((a.get("V(B)").unwrap().values[0] - 2.0).abs() < 1e-9);
    }

    /// The cache key changes with the deck and the ngspice version and is stable; a stored result reads back.
    #[test]
    fn cache_key_and_round_trip() {
        let a = cache_key("V1 a 0 1\n.op\n", "ngspice-47");
        assert_eq!(a, cache_key("V1 a 0 1\n.op\n", "ngspice-47"));
        assert_ne!(a, cache_key("V1 a 0 2\n.op\n", "ngspice-47"));
        assert_ne!(a, cache_key("V1 a 0 1\n.op\n", "ngspice-46"));
        assert_eq!(a.len(), 32);
        let mut w = bs_ngspice::NgWaves::default();
        w.analysis = "tran".into();
        w.plot = "tran1".into();
        w.x_name = "time".into();
        w.x = vec![0.0, 1e-6];
        w.series = vec![bs_ngspice::NgSeries { name: "V(A)".into(), raw: "a".into(), unit: "V".into(), values: vec![0.0, 0.5], imag: None }];
        let t = serde_json::to_string(&w).unwrap();
        let back: bs_ngspice::NgWaves = serde_json::from_str(&t).unwrap();
        assert_eq!(back.x, w.x);
        assert_eq!(back.series[0].values, vec![0.0, 0.5]);
    }
}
