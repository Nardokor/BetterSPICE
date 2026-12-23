//! Validation of one catalog model: extract -> run the class benches in ngspice (raw text with
//! `ngbehavior=ltpsa`, then the converter's ngspice-native deck) -> status, measurements, and for
//! direct-mapped discretes the deviation of our engine on the same benches.
//!
//! Status: `works` (raw vendor text runs), `converted` (only the converted deck runs), `encrypted`,
//! `broken` (reason with file:line and construct).

use crate::bench::{self, compared, discrete, engine_pins, put, x_at, y_at, Bench, Class};
use crate::convert::convert;
use crate::deck::Deck;
use crate::map::{map_model, numeric, Mapped};
use crate::ng::{self, Mode, NgFail, Plot};
use crate::parse::{DefRef, Library};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// One model to validate (sent to a worker as a JSON line).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    pub mpn: String,
    pub kind: String,
    /// Catalog `type`: `model:D` or `subckt`.
    #[serde(rename = "type")]
    pub ty: String,
    pub path: PathBuf,
    pub line: usize,
    #[serde(default)]
    pub pins: Vec<String>,
    /// Set by the pool when the raw text killed ngspice in a previous worker: (reason, at, construct).
    /// The new worker then runs only the converted deck.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_failed: Option<(String, String, String)>,
    /// Set by the pool when ngspice hung on this model: the new worker starts at the coarse relax
    /// level (`bench::RELAX_LADDER_TIMEOUT`) with longer timeouts.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub relax: u8,
    /// Pin-role probes that hung ngspice in an earlier worker (`Outcome::hang`): the pin-role search skips them, so a hang costs one
    /// worker restart and not the rest of the search.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skip: Vec<String>,
}

fn is_zero(x: &u8) -> bool {
    *x == 0
}

/// Engine vs ngspice on the same benches.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct EngineCmp {
    /// Largest |error| / tolerance over all compared points (<= 1 passes).
    pub worst: f64,
    /// Largest voltage error (V) and current error (A).
    pub max_dv: f64,
    pub max_di: f64,
    /// Where the worst point is: "fwd: V(bsk) at VBS=0.72 (ours .., ngspice ..)".
    pub at: String,
    pub pass: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Outcome {
    /// The vendor figures of a discrete part, for judging another engine part on the same bench (not stored).
    #[serde(skip)]
    pub figures: Option<crate::ic::discrete::Figures>,
    pub id: String,
    pub mpn: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reason: String,
    /// `file:line` the reason points at.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub at: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub construct: String,
    /// Converter rules applied (converted status) / conversion notes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub m: BTreeMap<String, f64>,
    /// Converted deck vs raw run: largest relative difference of the measurements (both ran).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xcheck: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<EngineCmp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mapped: Option<Mapped>,
    /// Behavioural fit (subcircuits): engine type, params, class approx, per-measure errors.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fit: Option<crate::ic::Fit>,
    #[serde(default)]
    pub ms: u64,
    /// The worker's ngspice cannot recover after this model: the pool restarts the process.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dead: bool,
    /// The raw text killed ngspice before the converted deck could run: rerun the job in a fresh
    /// worker with `Job::raw_failed`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub retry: bool,
    /// No run happened for this model (the worker process could not start, or died before it took the job): the outcome
    /// says nothing about the model, and `models validate` keeps a verdict it stored before (`pool::keeps_stored`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_verdict: bool,
    /// The simulator the benches ran in when it is not ngspice: "pspice" for Cadence-encrypted models
    /// (`crate::pspice_validate`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub sim: String,
    /// The pin-role probe that hung ngspice (the worker is dead): the pool reruns the job in a fresh worker with it in `Job::skip`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub hang: String,
    /// The graded convergence retry that made the benches pass (`bench::relaxed`), e.g.
    /// "L1: gear, gmin 1e-10, rshunt 1e12, reltol 1e-3"; empty when the plain bench ran.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub relaxed: String,
}

impl Outcome {
    /// The live-view fit of a discrete subcircuit from its figures, and the figures themselves. An IGBT behind the bench of
    /// a MOSFET gets no fit, and the reason says so.
    fn fit_figures(&mut self, kind: &str, class: Class, drive: crate::bench::MosDrive, perm: &[Option<usize>]) {
        let figures = crate::ic::discrete::Figures { class, drive: Some(drive), gate: None, m: self.m.clone() };
        self.fit = crate::ic::discrete::fit_discrete(kind, &figures, perm);
        if figures.is_igbt() {
            self.reason = format!("{}: at half the drain voltage it carries {:.1} % of the current. {}", crate::ic::discrete::IGBT_REASON, 100.0 * self.m["half_share"], self.reason).trim().to_string();
        }
        self.figures = Some(figures);
    }

    pub fn broken(job: &Job, reason: impl Into<String>, at: impl Into<String>) -> Outcome {
        Outcome { id: job.id.clone(), mpn: job.mpn.clone(), status: "broken".into(), reason: reason.into(), at: at.into(), ..Default::default() }
    }
}

/// A deck assembled for ngspice with the origin of every line.
pub struct Assembled {
    pub lines: Vec<String>,
    pub origin: Vec<Option<(usize, usize)>>,
}

/// The digital outputs of one card (XSPICE `a` cell or bridge, PSpice `U` gate), as net names in lower case. `types` holds the
/// type of every `.model` of the deck. A card whose layout is not known here gives all its nets.
fn digital_outputs(line: &str, types: &std::collections::HashMap<String, String>) -> Vec<String> {
    let low = line.to_ascii_lowercase();
    let mut w = low.split_whitespace();
    let Some(name) = w.next() else { return vec![] };
    let net = |t: &str| t.trim_start_matches('~').to_string();
    if name.starts_with('a') && name.len() > 1 {
        // ports: `net`, `~net`, `[a b c]` or `%vd(a b)`, a bracket holding one port; the model name is last
        let rest = low[low.find(name).unwrap() + name.len()..].to_string();
        let (mut ports, mut cur, mut depth) = (Vec::<Vec<String>>::new(), String::new(), 0);
        for c in rest.chars().chain([' ']) {
            match c {
                '[' | '(' => {
                    if depth == 0 {
                        ports.push(vec![]);
                    }
                    depth += 1;
                    cur = String::new();
                }
                ']' | ')' | ' ' | '\t' | ',' => {
                    if !cur.is_empty() && !cur.starts_with('%') {
                        match ports.last_mut() {
                            Some(p) if depth > 0 => p.push(net(&cur)),
                            _ => ports.push(vec![net(&cur)]),
                        }
                    }
                    cur = String::new();
                    if c == ']' || c == ')' {
                        depth -= 1;
                    }
                }
                _ => cur.push(c),
            }
        }
        let ty = ports.pop().and_then(|m| m.first().and_then(|m| types.get(m)).cloned()).unwrap_or_default();
        let outs = match ty.as_str() {
            "d_and" | "d_nand" | "d_or" | "d_nor" | "d_xor" | "d_xnor" | "d_buffer" | "d_inverter" | "d_tristate" | "d_pullup" | "d_pulldown" | "d_open_c" | "d_open_e" | "d_lut" | "d_genlut" | "d_state"
            | "d_fdiv" | "d_source" | "d_osc" | "dac_bridge" => 1,
            "d_dff" | "d_jkff" | "d_tff" | "d_srff" | "d_dlatch" | "d_srlatch" => 2,
            t if t.starts_with("d_") || t == "bidi_bridge" => ports.len(),
            _ => 0,
        };
        let from = ports.len().saturating_sub(outs);
        return ports.split_off(from).concat();
    }
    if name.starts_with('u') && name.len() > 1 {
        // `U1 nand(2) pwr gnd a b y timing io`: the supply nets are not digital, the last two words are models
        let t: Vec<&str> = low[low.find(name).unwrap() + name.len()..].split(|c: char| c.is_whitespace() || "(),".contains(c)).filter(|x| !x.is_empty()).collect();
        let args: Vec<usize> = t.iter().skip(1).map_while(|x| x.parse().ok()).collect();
        let end = t.iter().position(|x| x.contains('=')).unwrap_or(t.len()).saturating_sub(2);
        let nets: Vec<String> = t.iter().take(end).skip(1 + args.len() + 2).map(|x| x.to_string()).collect();
        let n = |k: usize| args.get(k).copied().unwrap_or(1);
        let outs = match t.first().copied().unwrap_or("") {
            "buf" | "inv" | "and" | "nand" | "or" | "nor" | "xor" | "nxor" | "buf3" | "inv3" | "and3" | "nand3" | "or3" | "nor3" | "xor3" | "nxor3" => 1,
            "bufa" | "inva" | "xora" | "nxora" | "buf3a" | "inv3a" => n(0),
            "anda" | "nanda" | "ora" | "nora" | "and3a" | "nand3a" | "or3a" | "nor3a" => n(1),
            "dff" | "jkff" | "srff" | "dltch" => 2 * n(0),
            _ => nets.len(),
        };
        return nets[nets.len().saturating_sub(outs)..].to_vec();
    }
    vec![]
}

/// Which pins of the subcircuit `root` a digital output is wired to, through the blocks inside it as well. A digital output on
/// node 0 corrupts ngspice's heap (measured on ngspice 47: the run ends normally and the next load ends the process, 5404),
/// so a grounded pin of this kind goes through 1 uOhm. Every other pin stays on node 0 itself.
pub fn digital_output_pins(dut: &Deck, root: &str) -> Vec<bool> {
    struct Sub {
        pins: Vec<String>,
        outs: std::collections::HashSet<String>,
        calls: Vec<Vec<String>>,
    }
    let mut types = std::collections::HashMap::new();
    let mut subs: std::collections::HashMap<String, Sub> = Default::default();
    for l in &dut.lines {
        let mut w = l.split(|c: char| c.is_whitespace() || c == '(').filter(|x| !x.is_empty());
        if w.next().is_some_and(|k| k.eq_ignore_ascii_case(".model")) {
            if let (Some(n), Some(t)) = (w.next(), w.next()) {
                types.insert(n.to_ascii_lowercase(), t.to_ascii_lowercase());
            }
        }
    }
    let mut open: Vec<String> = vec![];
    for l in &dut.lines {
        let w: Vec<String> = l.split_whitespace().take_while(|t| !t.contains('=') && !t.eq_ignore_ascii_case("params:")).map(|t| t.to_ascii_lowercase()).collect();
        match w.first().map(String::as_str) {
            Some(".subckt") if w.len() > 1 => {
                subs.entry(w[1].clone()).or_insert(Sub { pins: w[2..].to_vec(), outs: Default::default(), calls: vec![] });
                open.push(w[1].clone());
            }
            Some(".ends") => {
                open.pop();
            }
            Some(k) => {
                let Some(s) = open.last().and_then(|n| subs.get_mut(n)) else { continue };
                if k.starts_with('x') {
                    s.calls.push(w[1..].to_vec());
                } else {
                    s.outs.extend(digital_outputs(l, &types));
                }
            }
            None => {}
        }
    }
    // a call hands its block's output pins to the nets on them, until no net is added
    loop {
        let mut add: Vec<(String, String)> = vec![];
        for (n, s) in &subs {
            for c in &s.calls {
                let Some(inner) = c.last().and_then(|m| subs.get(m)) else { continue };
                for (net, pin) in c.iter().zip(&inner.pins) {
                    if inner.outs.contains(pin) && !s.outs.contains(net) {
                        add.push((n.clone(), net.clone()));
                    }
                }
            }
        }
        if add.is_empty() {
            break;
        }
        for (n, net) in add {
            subs.get_mut(&n).unwrap().outs.insert(net);
        }
    }
    subs.get(&root.to_ascii_lowercase()).map(|s| s.pins.iter().map(|p| s.outs.contains(p)).collect()).unwrap_or_default()
}

/// The `XDUT` lines of a bench, a grounded pin with a digital output on it off node 0 ([`digital_output_pins`]).
pub fn dut_lines(dut: &Deck, nodes: &[String], model: &str) -> Vec<String> {
    let out = if nodes.iter().any(|n| n == "0") { digital_output_pins(dut, model) } else { vec![] };
    let off = |k: usize| nodes[k] == "0" && out.get(k) == Some(&true);
    if !(0..nodes.len()).any(off) {
        return vec![format!("XDUT {} {model}", nodes.join(" "))];
    }
    let nodes: Vec<&str> = (0..nodes.len()).map(|k| if off(k) { "gnd_bench" } else { nodes[k].as_str() }).collect();
    vec!["RGNDBENCH gnd_bench 0 1e-6".into(), format!("XDUT {} {model}", nodes.join(" "))]
}

pub fn assemble(dut: &Deck, title: &str, bench_lines: &[String]) -> Assembled {
    let mut lines = vec![format!("* {title}")];
    let mut origin = vec![None];
    for (l, o) in dut.lines.iter().zip(dut.origin.iter()) {
        lines.push(l.clone());
        origin.push(*o);
    }
    for l in bench_lines {
        lines.push(l.clone());
        origin.push(None);
    }
    lines.push(".end".into());
    origin.push(None);
    Assembled { lines, origin }
}

/// "file:line" of an ngspice failure, plus the offending text.
fn locate(lib: &Library, a: &Assembled, f: &NgFail) -> (String, String) {
    for &n in &f.lines {
        if n >= 1 && n <= a.lines.len() {
            let text = a.lines[n - 1].clone();
            if let Some((fi, ln)) = a.origin[n - 1] {
                return (format!("{}:{}", lib.display(fi), ln), text);
            }
        }
    }
    // name-based: an ngspice message usually quotes the instance or model
    for tok in f.message.split(|c: char| c.is_whitespace() || c == '\'' || c == '"' || c == ':' || c == ',' || c == '(' || c == ')') {
        if tok.len() < 2 {
            continue;
        }
        let low = tok.to_ascii_lowercase();
        if matches!(low.as_str(), "error" | "line" | "netlist" | "model" | "unknown" | "the" | "no" | "of" | "in" | "for" | "subcircuit" | "could" | "not" | "find" | "warning") {
            continue;
        }
        for (i, l) in a.lines.iter().enumerate() {
            if let Some((fi, ln)) = a.origin[i] {
                if l.to_ascii_lowercase().split_whitespace().next().map(|w| w == low).unwrap_or(false) {
                    return (format!("{}:{}", lib.display(fi), ln), l.clone());
                }
            }
        }
    }
    (String::new(), String::new())
}

/// `BSPICE_MODELS_TIMING=<file>`: append `<model>	<stage>	<ms>` for the slow stages of a validation (where a model's
/// seconds go, besides the ngspice runs the decks of `BSPICE_MODELS_DUMP` time).
fn timing(model: &str, stage: &str, since: Instant) {
    if let Some(f) = std::env::var_os("BSPICE_MODELS_TIMING") {
        use std::io::Write;
        if let Ok(mut h) = std::fs::OpenOptions::new().create(true).append(true).open(f) {
            let _ = writeln!(h, "{model}	{stage}	{}", since.elapsed().as_millis());
        }
    }
}

pub struct Worker {
    lib: Option<(PathBuf, Library)>,
    last_plots: Option<Vec<Plot>>,
    pub search: Vec<PathBuf>,
    pub timeout: Duration,
    /// Set after ngspice reported it cannot recover: the process must exit.
    pub dead: bool,
    /// Worker process: announce every ngspice run on stdout (`@@>bench<TAB>mode`) so the pool can say where
    /// ngspice crashed and retry a raw-text crash with the converted deck alone.
    pub crumbs: bool,
    /// The model's name in the converted deck when the converter renamed it (`Converted::model_renames`).
    native_name: Option<String>,
    /// First relax level of the ladder (3 after a timeout, see `Job::relax`).
    pub start_level: u8,
    /// Highest relax level a passing bench needed in the current job, and its description.
    pub used_level: u8,
    pub used_note: String,
    /// Highest relax level to try (pin-order searches retry less).
    pub max_level: u8,
    /// Pin-role search probes: ngspice options that give up on a hopeless operating point quickly (no gmin /
    /// source stepping) instead of the bench's own.
    pub fast_opts: bool,
    /// Kind of the last bench failure (`run` = convergence / analysis, `load` = netlist, `timeout`, ...).
    pub last_fail_kind: &'static str,
    /// The raw vendor text ran into the time limit in this job and the converted deck then ran: later benches of the job go to
    /// the converted deck at once instead of waiting out the limit again (TLV9042: 2 x 20 s of a hopeless raw sweep, 1.4 s
    /// converted).
    raw_timed_out: bool,
    /// The converted deck was cross-checked against the raw text once in this job (or failed that): it is not run again as a check. An op-amp
    /// job calls `run_status` for every pin order, supply and sweep, and a converted deck that does not converge (OPAx211: 35 s of failed
    /// retries per call, the last one a timeout that is fatal to the worker) cost the whole 150 s of the job.
    xcheck_done: bool,
    /// Its result (later calls of the job carry it).
    xcheck_val: Option<f64>,
    /// A convergence failure of the raw text (not only a timeout) also sends the rest of the job to the converted deck once that
    /// ran: set for comparators, whose threshold sweep fails in the raw text through three relax levels for every bench (TLV9042:
    /// 8 s of failed raw runs, 1.4 s of converted ones).
    pub skip_failed_raw: bool,
    /// Hold the junction-temperature pin at 25 °C from the first try (the second pass over a MOSFET subcircuit that runs but does not
    /// behave like a MOSFET with the pin left to the model: Wolfspeed CPM2 / CPM3 take their junction temperature from it).
    hold_tj: bool,
    /// The model's own text says it is for transient analysis only (a chopper-stabilised amplifier such as the LTC2053): the DC and AC
    /// benches of the op-amp class read nothing from it, so its gain stage is read from a transient (`ic::gain::gain_bench_tran`).
    pub tran_only: bool,
    /// Only these relax levels are run (empty: the whole ladder). The op-amp swing sweep runs the slow levels 2 and 5 only after the
    /// sweep inside the rails failed too (see `ic.rs`).
    pub only_levels: Vec<u8>,
    /// `Job::skip` of the job in hand.
    pub skip: Vec<String>,
    /// The pin-role probe that hung ngspice in this job.
    pub hang: Option<String>,
    /// Start of the job in hand (for `BSPICE_MODELS_TIMING`).
    job_start: Instant,
}

impl Worker {
    pub fn new(search: Vec<PathBuf>) -> Worker {
        Worker { lib: None, last_plots: None, search, timeout: Duration::from_secs(12), dead: false, crumbs: false, native_name: None, start_level: 0, used_level: 0, used_note: String::new(), max_level: u8::MAX, fast_opts: false, last_fail_kind: "", raw_timed_out: false, xcheck_done: false, xcheck_val: None, skip_failed_raw: false, hold_tj: false, only_levels: vec![], skip: vec![], hang: None, job_start: Instant::now(),
            tran_only: false,
        }
    }

    /// Announce the run about to start (see `crumbs`).
    fn crumb(&self, b: &Bench, mode: Mode) {
        if self.crumbs {
            use std::io::Write;
            let mut so = std::io::stdout();
            let _ = writeln!(so, "@@>{}\t{:?}", b.name, mode);
            let _ = so.flush();
        }
    }

    fn take_library(&mut self, path: &PathBuf) -> (PathBuf, Library) {
        match self.lib.take() {
            Some((p, l)) if &p == path => (p, l),
            _ => {
                let mut lib = Library::with_search(self.search.clone());
                lib.load_file(path);
                (path.clone(), lib)
            }
        }
    }

    /// Run the benches of one deck in one mode. Ok(plots) or Err((bench, failure, assembled)).
    fn run_benches(&mut self, deck: &Deck, benches: &[Bench], prefix: char, model: &str, mode: Mode) -> Result<Vec<Plot>, (String, NgFail, Assembled)> {
        let mut plots = vec![];
        // the converted deck may have renamed the model (numeric `.model` names)
        let native = self.native_name.clone().filter(|_| mode == Mode::Native);
        let model = native.as_deref().unwrap_or(model);
        for b in benches {
            // the diode's high-current bench (V4) only adds the series resistance to the fit: a model that does not run
            // there keeps the result of the other benches
            if b.name == crate::bench::OPTIONAL_BENCH {
                // one try of a few seconds, no relax ladder: a vendor model that does not converge at tens of amperes
                // must not hold the part for the ladder's minutes (KiCad zener.lib's DI_ cards)
                let saved = (self.timeout, self.max_level);
                self.timeout = self.timeout.min(Duration::from_secs(6));
                self.max_level = 0;
                plots.push(self.run_bench(deck, b, prefix, model, mode).unwrap_or_default());
                (self.timeout, self.max_level) = saved;
                continue;
            }
            plots.push(self.run_bench(deck, b, prefix, model, mode).map_err(|(f, a)| (b.name.clone(), f, a))?);
        }
        Ok(plots)
    }

    /// `run_bench` for the part's own name: the converted deck may have renamed the model (`native_name`).
    pub(crate) fn run_bench_named(&mut self, deck: &Deck, b: &Bench, prefix: char, name: &str, mode: Mode) -> Result<Plot, (NgFail, Assembled)> {
        let native = self.native_name.clone().filter(|_| mode == Mode::Native);
        let model = native.as_deref().unwrap_or(name).to_string();
        self.run_bench(deck, b, prefix, &model, mode)
    }

    /// One bench with the graded convergence retries (`bench::relaxed`): a convergence failure
    /// (not a netlist error, not a timeout) is retried at the next level. The level that made the
    /// bench pass is kept in `used_level` / `used_note`.
    pub(crate) fn run_bench(&mut self, deck: &Deck, b: &Bench, prefix: char, model: &str, mode: Mode) -> Result<Plot, (NgFail, Assembled)> {
        let ladder: &[u8] = if self.start_level >= 3 { &crate::bench::RELAX_LADDER_TIMEOUT } else { &crate::bench::RELAX_LADDER };
        let mut first: Option<(NgFail, Assembled)> = None;
        for &level in ladder {
            if level > self.max_level && first.is_some() {
                break;
            }
            if !self.only_levels.is_empty() && !self.only_levels.contains(&level) {
                continue;
            }
            let (lines, rev, note) = match crate::bench::relaxed(b, level) {
                None if self.fast_opts => (b.spice_lines_opts(prefix, model, &format!(".options reltol={} abstol=1e-9 vntol=1e-4 itl1=100 itl2=50", crate::text::fmt_num(b.reltol.max(1e-3)))), false, ""),
                None => (b.spice_lines(prefix, model), false, ""),
                Some((nb, opts, rev, note)) => (nb.spice_lines_opts(prefix, model, &opts), rev, note),
            };
            let a = assemble(deck, &format!("bspice model bench {} {}", model, b.name), &lines);
            if std::env::var_os("BSPICE_MODELS_DUMP").is_some() {
                let d = std::env::var_os("BSPICE_MODELS_DUMP").unwrap();
                let safe: String = model.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
                let _ = std::fs::write(PathBuf::from(d).join(format!("{safe}-{}-{:?}-L{level}.cir", b.name, mode)), a.lines.join("\n"));
            }
            let timeout = if (3..5).contains(&level) { self.timeout.mul_f64(1.5) } else { self.timeout };
            self.crumb(b, mode);
            let t_ng = Instant::now();
            let ng_result = ng::run(&a.lines, mode, timeout);
            timing(model, &format!("ngspice {} {:?} L{level} {}", b.name, mode, if ng_result.is_ok() { "ok" } else { "failed" }), t_ng);
            match ng_result {
                Ok(mut p) => {
                    if rev {
                        p.reverse();
                    }
                    if level > self.used_level {
                        self.used_level = level;
                        self.used_note = note.to_string();
                    }
                    return Ok(p);
                }
                Err(f) => {
                    if f.fatal {
                        self.dead = true;
                    }
                    // BSPICE_MODELS_DEBUG=<dir>: keep failing decks for inspection
                    if let Some(d) = std::env::var_os("BSPICE_MODELS_DEBUG") {
                        let safe: String = model.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
                        let _ = std::fs::write(PathBuf::from(d).join(format!("{safe}-{}-{:?}-L{level}.cir", b.name, mode)), format!("{}\n* ngspice: {}\n", a.lines.join("\n"), f.message));
                    }
                    // netlist errors do not depend on options; a dead ngspice cannot retry
                    let retry = f.kind == "run" && !f.fatal;
                    if first.is_none() {
                        first = Some((f, a));
                    }
                    if !retry {
                        break;
                    }
                }
            }
        }
        let f = first.unwrap();
        // last resort for DC sweeps: from the easy split point out to both ends. The first half steps from the
        // sweep's own start (the easy end) to the split point, so that point is reached warm, not solved cold;
        // the cold start of the second half must agree with it there. Only when the start itself cannot be
        // stepped do both halves run cold from the split point (the bench's own bias value).
        if f.0.kind == "run" && !self.dead && self.max_level >= 2 {
            let bench_title = format!("bspice model bench {} {}", model, b.name);
            let mut warm_ok = false;
            if let Some((a, c, opts)) = crate::bench::split_sweep(b) {
                let la = assemble(deck, &bench_title, &a.spice_lines_opts(prefix, model, &opts));
                self.crumb(b, mode);
                match ng::run(&la.lines, mode, self.timeout) {
                    Ok(pa) => {
                        warm_ok = true;
                        let lc = assemble(deck, &bench_title, &c.spice_lines_opts(prefix, model, &opts));
                        self.crumb(b, mode);
                        match ng::run(&lc.lines, mode, self.timeout) {
                            Ok(pc) => {
                                if crate::bench::split_agrees(&pa, &pc) {
                                    if self.used_level < 4 {
                                        self.used_level = 4;
                                        self.used_note = "gear, gmin 1e-10, rshunt 1e12, sweep split at the midpoint, stepped from the sweep start".into();
                                    }
                                    let mut first_half = pa;
                                    first_half.reverse();
                                    return Ok(crate::bench::join_split(first_half, pc));
                                }
                            }
                            Err(e) => self.dead |= e.fatal,
                        }
                    }
                    Err(e) => self.dead |= e.fatal,
                }
            }
            if !warm_ok && !self.dead {
                if let Some((a, c, opts)) = crate::bench::split_sweep_cold(b) {
                    let la = assemble(deck, &bench_title, &a.spice_lines_opts(prefix, model, &opts));
                    self.crumb(b, mode);
                    match ng::run(&la.lines, mode, self.timeout) {
                        Ok(pa) => {
                            let lc = assemble(deck, &bench_title, &c.spice_lines_opts(prefix, model, &opts));
                            self.crumb(b, mode);
                            match ng::run(&lc.lines, mode, self.timeout) {
                                Ok(pc) => {
                                    if self.used_level < 4 {
                                        self.used_level = 4;
                                        self.used_note = "gear, gmin 1e-10, rshunt 1e12, sweep split at the midpoint".into();
                                    }
                                    return Ok(crate::bench::join_split(pa, pc));
                                }
                                Err(e) => self.dead |= e.fatal,
                            }
                        }
                        Err(e) => self.dead |= e.fatal,
                    }
                }
            }
        }
        self.last_fail_kind = f.0.kind;
        Err(f)
    }

    pub fn validate(&mut self, job: &Job) -> Outcome {
        let t0 = Instant::now();
        self.job_start = t0;
        self.skip = job.skip.clone();
        self.hang = None;
        self.start_level = job.relax;
        self.used_level = 0;
        self.used_note.clear();
        let saved = self.timeout;
        if job.relax > 0 {
            self.timeout = self.timeout.mul_f64(1.5);
        }
        let mut o = self.validate_inner(job);
        self.timeout = saved;
        o.ms = t0.elapsed().as_millis() as u64;
        o.dead = self.dead;
        if self.dead {
            o.hang = self.hang.take().unwrap_or_default();
        }
        if self.used_level > 0 && (o.status == "works" || o.status == "converted") {
            o.relaxed = format!("L{}: {}", self.used_level, self.used_note);
        }
        o
    }

    fn validate_inner(&mut self, job: &Job) -> Outcome {
        let path = job.path.clone();
        if !path.is_file() {
            return Outcome::broken(job, format!("Model file {} does not exist (catalog out of date).", path.display()), String::new());
        }
        let (p, mut lib) = self.take_library(&path);
        timing(&job.mpn, "library loaded", self.job_start);
        let o = self.validate_lib(job, &mut lib, &path);
        self.lib = Some((p, lib));
        o
    }

    fn validate_lib(&mut self, job: &Job, lib: &mut Library, path: &PathBuf) -> Outcome {
        let path = path.clone();
        let Some(fid) = lib.file_index(&path).or(if lib.files.is_empty() { None } else { Some(0) }) else {
            return Outcome::broken(job, format!("Cannot read {}.", path.display()), String::new());
        };
        if let Some((line, marker)) = &lib.files[fid].encrypted {
            return Outcome { id: job.id.clone(), mpn: job.mpn.clone(), status: "encrypted".into(), reason: format!("{marker}: the vendor file is encrypted."), at: format!("{}:{}", lib.display(fid), line), ..Default::default() };
        }
        let def = lib.at_line(fid, job.line).or_else(|| {
            if job.ty == "subckt" {
                lib.find_subckt(&job.mpn, Some(fid)).map(DefRef::Subckt)
            } else {
                lib.find_model(&job.mpn, Some(fid)).map(DefRef::Model)
            }
        });
        let Some(def) = def else {
            return Outcome::broken(job, format!("No .model / .subckt `{}` at {}:{}.", job.mpn, lib.display(fid), job.line), format!("{}:{}", lib.display(fid), job.line));
        };
        let t_closure = Instant::now();
        let deck = crate::deck::closure_full(lib, def);
        timing(&job.mpn, "closure", t_closure);
        let lib: &Library = lib;
        if let Some((f, l, m)) = &deck.encrypted {
            return Outcome { id: job.id.clone(), mpn: job.mpn.clone(), status: "encrypted".into(), reason: format!("{m}: the model body is encrypted."), at: format!("{}:{}", lib.display(*f), l), ..Default::default() };
        }
        let (name, mtype, pins, pchan, mparams) = match def {
            DefRef::Model(i) => {
                let m = &lib.models[i];
                (m.name.clone(), m.mtype.clone(), vec![], m.params.iter().any(|p| p.key == "pchan"), Some(m.params.clone()))
            }
            DefRef::Subckt(i) => {
                let s = &lib.subckts[i];
                (s.name.clone(), String::new(), s.pins.clone(), false, None)
            }
        };
        // numeric env of the file's global .param cards
        let mut env: HashMap<String, f64> = HashMap::new();
        for (l, _) in deck.lines.iter().zip(deck.origin.iter()) {
            if l.to_ascii_lowercase().starts_with(".param") {
                for (k, v) in crate::convert::param_assignments(l) {
                    if let Ok(x) = crate::expr::eval_const(&v, &env) {
                        env.insert(k.to_ascii_lowercase(), x);
                    }
                }
            }
        }
        let class = Class::of(&job.kind, &mtype, pchan);
        let dialect = lib.files[fid].features.dialect().to_string();
        let t_convert = Instant::now();
        let conv = convert(lib, &deck, &dialect);
        timing(&job.mpn, "convert", t_convert);
        self.native_name = Some(conv.native_name(&name).to_string()).filter(|n| *n != name);
        self.raw_timed_out = false;
        self.xcheck_done = false;
        self.xcheck_val = None;
        self.skip_failed_raw = false;
        let missing = deck.missing.first().cloned();
        if let Some((mname, mf, ml)) = &missing {
            let card = deck.origin.iter().position(|o| *o == Some((*mf, *ml))).map(|i| deck.lines[i].clone()).unwrap_or_default();
            let mut o = Outcome::broken(job, format!("`{mname}` is used but defined nowhere in {} or its includes.", lib.display(*mf)), format!("{}:{}", lib.display(*mf), ml));
            o.construct = crate::parse::shorten(&card, 160);
            return o;
        }
        // the catalog entry's pins as role letters (`B E C`: the model audit settled the node order from a header pin
        // list or a bench, agent B) name the subcircuit nodes the header calls `1 2 3`; the library places it that way
        let pins = settled_pins(&job.pins, &pins).unwrap_or(pins);
        if let (DefRef::Subckt(_), Some(xc)) = (def, discrete_subckt_class(&job.kind, &pins)) {
            return self.validate_discrete_subckt(job, lib, &deck, &conv, xc, &name, &pins);
        }
        if class.is_discrete() {
            // AKO-expanded params for mapping
            let params = match def {
                DefRef::Model(i) => {
                    let m = &lib.models[i];
                    if m.ako.is_some() {
                        crate::parse::parse_model_card(conv.deck.lines.iter().find(|l| l.to_ascii_lowercase().starts_with(".model") && l.split_whitespace().nth(1).map(|n| n.eq_ignore_ascii_case(&m.name)).unwrap_or(false)).map(|s| s.as_str()).unwrap_or(""))
                            .map(|x| x.3)
                            .unwrap_or_else(|| mparams.clone().unwrap_or_default())
                    } else {
                        mparams.clone().unwrap_or_default()
                    }
                }
                _ => vec![],
            };
            // PSpice / HSPICE cards: `Lambda=1m2` is 1m there (and in ngspice), not LTspice's RKM 1.2m (convert::model_number_text)
            // AT1: the ampere letters of a current parameter (`IK=9.78A`) as the deck hands them to ngspice (ngcompat), so the
            // live parameters are the numbers Simulate runs, not atto (spice_num reads `a` as 1e-18)
            let units = crate::ngcompat::values_have_units(params.iter().filter_map(|p| p.value.as_deref()));
            let params: Vec<crate::parse::Param> = params
                .into_iter()
                .map(|mut p| {
                    if let Some((t, false)) = p.value.as_deref().and_then(|v| crate::convert::model_number_text(&dialect, v)) {
                        p.value = Some(t);
                    }
                    if let Some(t) = p.value.as_deref().and_then(|v| crate::ngcompat::model_value(&dialect, &p.key, v, units)) {
                        p.value = Some(t);
                    }
                    p
                })
                .collect();
            let nums = numeric(&params, &env).unwrap_or_default();
            let bv = ["bv", "vb", "vrb", "var"].iter().find_map(|k| nums.get(*k).copied());
            let mut benches = discrete(class, bv);
            let mut gate = None;
            if let Class::Mos { vdmos: true, .. } = class {
                if let (Some(k), Some(vto)) = (nums.get("ksubthres"), nums.get("vto").or(nums.get("vth0"))) {
                    // the converted deck carries the raised ksubthres (convert::vdmos_ksubthres); a card the
                    // converter makes safe needs no gate limit (the raw text fails, the converted one runs)
                    if let Some(vg) = bench::vdmos_vg_limit(*vto, crate::convert::vdmos_ksubthres(*k)) {
                        bench::limit_gate(&mut benches, vg);
                        gate = Some(vg);
                    }
                }
            }
            let mapped = map_model(&mtype, &job.kind, &params, &env);
            let mut o = self.run_status(job, lib, &deck, &conv, &benches, class.prefix(), &name, missing);
            if !o.status.starts_with("broken") && o.status != "encrypted" {
                if let Some(plots) = self.last_plots.take() {
                    o.m = discrete_measures(class, &plots);
                    if let Class::Bjt { pnp } = class {
                        let x = self.bjt_sat_extras(&deck, &conv, &o.status, None, class.prefix(), &name, pnp);
                        o.m.extend(x);
                        if let Err(why) = crate::bench::bjt_sat_sane(&o.m) {
                            o.status = "broken".into();
                            o.reason = format!("Runs, but is not a plausible transistor: {why}.");
                            o.mapped = Some(mapped);
                            return o;
                        }
                    }
                    if mapped.class != "accurate-only" {
                        let mut e = engine_compare(class, &benches, &plots, &mapped);
                        if !e.pass && e.worst.is_finite() && e.worst < 1e4 && !self.dead {
                            // ngspice at the suite reltol may itself be off by ~tolerance: compare
                            // against a reltol 1e-10 reference (as bs-verify does)
                            let fine: Vec<Bench> = benches.iter().cloned().map(|mut b| {
                                b.reltol = 1e-10;
                                b
                            }).collect();
                            let (d, mode) = if o.status == "converted" { (&conv.deck, Mode::Native) } else { (&deck, Mode::Ltpsa) };
                            if let Ok(p2) = self.run_benches(d, &fine, class.prefix(), &name, mode) {
                                let mut e2 = engine_compare(class, &benches, &p2, &mapped);
                                if e2.worst < e.worst {
                                    e2.at = format!("{} [ngspice reference at reltol 1e-10]", e2.at);
                                    e = e2;
                                }
                            }
                        }
                        o.engine = Some(e);
                    }
                    // approx: the mapped card drops parameters that matter; a quick_model fit to the
                    // vendor curves can be the better live equivalent (kept when its error is lower)
                    if mapped.class == "approx" {
                        let ident: Vec<Option<usize>> = (0..engine_pins(class).len()).map(Some).collect();
                        let figures = crate::ic::discrete::Figures { class, drive: None, gate, m: o.m.clone() };
                        if let Some(mut f) = crate::ic::discrete::fit_discrete(&job.kind, &figures, &ident) {
                            let largest = |e: &BTreeMap<String, f64>| e.values().cloned().fold(0.0, f64::max);
                            let mapped_err = figures.errors(&mapped.ty, mapped.variant.as_deref(), &mapped.params).map_or(f64::MAX, |e| largest(&e));
                            // keep the vendor's dynamic / breakdown parameters the DC fit does not set
                            let mut merged = mapped.params.clone();
                            for (k, v) in &f.params {
                                merged.insert(k.clone(), *v);
                            }
                            if let Some(e) = figures.errors(&f.ty, f.variant.as_deref(), &merged).filter(|e| largest(e) <= f.max_err.max(1e-3) * 2.0) {
                                f.params = merged;
                                f.judge(e);
                            }
                            if f.max_err < mapped_err {
                                o.fit = Some(f);
                            }
                        }
                        o.figures = Some(figures);
                    }
                }
            }
            o.mapped = Some(mapped);
            return o;
        }
        // subcircuits (macromodels with many behavioural sources need more time per sweep)
        let saved = self.timeout;
        self.timeout = self.timeout.max(Duration::from_secs(20));
        timing(&job.mpn, "before benches", self.job_start);
        let o = crate::ic::validate_ic(self, job, lib, &deck, &conv, class, &name, &pins, missing);
        timing(&job.mpn, "benches done", self.job_start);
        self.timeout = saved;
        o
    }
}

// The last successful plots of run_status (kept outside the Outcome to avoid serialising them).
impl Worker {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn run_status(&mut self, job: &Job, lib: &Library, deck: &Deck, conv: &crate::convert::Converted, benches: &[Bench], prefix: char, name: &str, missing: Option<(String, usize, usize)>) -> Outcome {
        let mut o = Outcome { id: job.id.clone(), mpn: job.mpn.clone(), ..Default::default() };
        // (a job marked [`crate::pool::RAW_AGAIN`] runs the raw text once more with the reduced bench)
        if let Some((reason, at, construct)) = job.raw_failed.as_ref().filter(|_| !job.skip.iter().any(|s| s == crate::pool::RAW_AGAIN)) {
            // second attempt: the raw text already killed ngspice, run only the converted deck
            let mut conv_fail = String::new();
            if conv.unsupported().is_none() {
                match self.run_benches(&conv.deck, benches, prefix, name, Mode::Native) {
                    Ok(plots) => {
                        o.status = "converted".into();
                        o.rules = conv.rules.keys().cloned().collect();
                        self.last_plots = Some(plots);
                        return o;
                    }
                    // keep why the converted deck failed too (only the raw failure was reported)
                    Err((b, f, _)) => conv_fail = format!(", converted deck, {b} bench: {}", f.message),
                }
            }
            o.status = "broken".into();
            o.reason = format!("{reason}{conv_fail}");
            o.at = at.clone();
            o.construct = construct.clone();
            return o;
        }
        if self.raw_timed_out && conv.unsupported().is_none() && !self.dead {
            // the raw text already used up the time limit on this model: go straight to the converted deck
            if let Ok(plots) = self.run_benches(&conv.deck, benches, prefix, name, Mode::Native) {
                o.status = "converted".into();
                o.rules = conv.rules.keys().cloned().collect();
                self.last_plots = Some(plots);
                return o;
            }
        }
        // a card ngspice runs as written but reads differently from the author (RKM `Lambda=1m2`,
        // convert::NGSPICE_REQUIRED_RULES): the converted text is the model, as in the accurate path
        if conv.required().is_some() && conv.unsupported().is_none() && !self.dead {
            if let Ok(plots) = self.run_benches(&conv.deck, benches, prefix, name, Mode::Native) {
                o.status = "converted".into();
                o.rules = conv.rules.keys().cloned().collect();
                self.last_plots = Some(plots);
                return o;
            }
        }
        let raw = self.run_benches(deck, benches, prefix, name, Mode::Ltpsa);
        if self.dead {
            // ngspice died on the raw text: report it, the worker restarts (and the pool reruns the
            // job with only the converted deck)
            if let Err((b, f, a)) = &raw {
                let (at, text) = locate(lib, a, f);
                o.status = "broken".into();
                o.reason = format!("ngspice ({b} bench, raw text) failed fatally: {}", f.message);
                o.at = at;
                o.construct = crate::parse::shorten(&text, 160);
                // the converted deck is worth a run when it differs from the raw text, also when no rule is recorded for the
                // difference (`pi` -> its value in a `.param`: ngspice's numparam does not know it)
                o.retry = conv.unsupported().is_none() && (!conv.rules.is_empty() || conv.deck.lines != deck.lines);
                return o;
            }
        }
        let rules: Vec<String> = conv.rules.keys().cloned().collect();
        match raw {
            Ok(plots) => {
                o.status = "works".into();
                // cross-check the converted deck when it differs from the raw text
                // (the IC classes run a bench set per pin order, supply and sweep: there it is done once per job, without the relax ladder and inside
                // a few seconds; a check is not worth the time of the job)
                let ic = matches!(job.kind.as_str(), "opamp" | "comparator" | "regulator" | "reference");
                if conv.unsupported().is_none() && !conv.rules.is_empty() && !self.dead && !(ic && self.xcheck_done) {
                    let saved = (self.timeout, self.max_level);
                    if ic {
                        self.xcheck_done = true;
                        self.timeout = self.timeout.min(Duration::from_secs(6));
                        self.max_level = 0;
                    }
                    if let Ok(cp) = self.run_benches(&conv.deck, benches, prefix, name, Mode::Native) {
                        o.xcheck = Some(max_rel_diff(&plots, &cp));
                        if ic {
                            self.xcheck_val = o.xcheck;
                        }
                    }
                    (self.timeout, self.max_level) = saved;
                } else if ic {
                    o.xcheck = self.xcheck_val;
                }
                o.rules = rules;
                self.last_plots = Some(plots);
            }
            Err((b, f, a)) => {
                let (at, text) = locate(lib, &a, &f);
                let raw_reason = format!("{} bench: {}", b, f.message);
                if let Some(e) = conv.unsupported() {
                    o.status = "broken".into();
                    o.reason = format!("{} (raw text also fails: {raw_reason})", e.message);
                    o.at = format!("{}:{}", e.file, e.line);
                    o.construct = e.construct.clone();
                    return o;
                }
                if self.dead {
                    o.status = "broken".into();
                    o.reason = raw_reason;
                    o.at = at;
                    o.construct = crate::parse::shorten(&text, 160);
                    return o;
                }
                match self.run_benches(&conv.deck, benches, prefix, name, Mode::Native) {
                    Ok(plots) => {
                        o.status = "converted".into();
                        o.rules = rules;
                        self.last_plots = Some(plots);
                        if f.kind == "timeout" || (self.skip_failed_raw && f.kind == "run") {
                            self.raw_timed_out = true;
                        }
                    }
                    Err((b2, f2, a2)) => {
                        let (at2, text2) = locate(lib, &a2, &f2);
                        o.status = "broken".into();
                        if let Some((mname, mf, ml)) = &missing {
                            o.reason = format!("Subcircuit or model `{mname}` is used but defined nowhere in {} or its includes (ngspice: {}).", lib.display(*mf), f.message);
                            o.at = format!("{}:{}", lib.display(*mf), ml);
                            return o;
                        }
                        o.reason = if f2.message == f.message { raw_reason } else { format!("{raw_reason}. Converted deck, {b2} bench: {}", f2.message) };
                        o.at = if at.is_empty() { at2 } else { at };
                        o.construct = crate::parse::shorten(if text.is_empty() { &text2 } else { &text }, 160);
                        if f.kind == "timeout" {
                            o.reason = format!("{b} bench: {}", f.message);
                        }
                    }
                }
            }
        }
        o
    }
}

/// Largest relative difference between two runs of the same benches (all common vectors).
pub fn max_rel_diff(a: &[Plot], b: &[Plot]) -> f64 {
    let mut worst: f64 = 0.0;
    for (pa, pb) in a.iter().zip(b.iter()) {
        for (k, va) in &pa.v {
            if let Some(vb) = pb.v.get(k) {
                let scale = va.iter().fold(0.0f64, |m, x| m.max(x.abs())).max(1e-9);
                for (x, y) in va.iter().zip(vb.iter()) {
                    worst = worst.max((x - y).abs() / scale);
                }
            }
        }
        for (k, va) in &pa.c {
            if let Some(vb) = pb.c.get(k) {
                let scale = va.iter().fold(0.0f64, |m, x| m.max(x.0.hypot(x.1))).max(1e-12);
                for (x, y) in va.iter().zip(vb.iter()) {
                    worst = worst.max((x.0 - y.0).hypot(x.1 - y.1) / scale);
                }
            }
        }
    }
    worst
}

/// Key measurements of a discrete from its bench plots.
pub fn discrete_measures(class: Class, plots: &[Plot]) -> BTreeMap<String, f64> {
    let mut m = BTreeMap::new();
    match class {
        Class::Diode => {
            if let Some(p) = plots.first() {
                if let (Some(vk), Some(iv)) = (p.get("v(bsk)"), p.get("i(vbs)")) {
                    let i: Vec<f64> = iv.iter().map(|x| -x).collect();
                    put(&mut m, "vf_1m", y_at(&i, vk, 1e-3));
                    put(&mut m, "vf_10m", y_at(&i, vk, 1e-2));
                    put(&mut m, "vf_100m", y_at(&i, vk, 0.1));
                    put(&mut m, "vf_1", y_at(&i, vk, 1.0));
                }
            }
            // the high-current bench (bench.rs `fwdhi`): the forward drop at 3, 10 and 30 A where the part reaches them
            if let Some(p) = plots.get(2) {
                if let (Some(vk), Some(iv)) = (p.get("v(bsk)"), p.get("i(vbs)")) {
                    let i: Vec<f64> = iv.iter().map(|x| -x).collect();
                    put(&mut m, "vf_3", y_at(&i, vk, 3.0));
                    put(&mut m, "vf_10", y_at(&i, vk, 10.0));
                    put(&mut m, "vf_30", y_at(&i, vk, 30.0));
                }
            }
            if let Some(p) = plots.get(1) {
                if let (Some(vk), Some(iv)) = (p.get("v(bsk)"), p.get("i(vbs)")) {
                    let i: Vec<f64> = iv.iter().map(|x| -x).collect();
                    put(&mut m, "ir_5v", y_at(vk, &i, -5.0).map(|x| -x));
                    // breakdown only when the -1 mA crossing is a real knee (not a resistive path)
                    let vr = y_at(&i, vk, -1e-3).map(|x| -x);
                    put(&mut m, "vbr_1m", vr.filter(|v| *v > 1.0));
                    // below that it conducts both ways: a pair of diodes back to back never gets to -5 V on this bench
                    put(&mut m, "vr_1m", vr.filter(|v| *v <= 1.0));
                }
            }
        }
        Class::Bjt { pnp } => {
            let s = if pnp { -1.0 } else { 1.0 };
            if let Some(p) = plots.first() {
                if let (Some(ic), Some(ib)) = (p.get("i(vce)"), p.get("i(vbe)")) {
                    let icv: Vec<f64> = ic.iter().map(|x| -x * s).collect();
                    let ibv: Vec<f64> = ib.iter().map(|x| -x * s).collect();
                    let vbe: Vec<f64> = p.x.iter().map(|x| x * s).collect();
                    put(&mut m, "vbe_1m", y_at(&icv, &vbe, 1e-3));
                    let hfe: Vec<f64> = icv.iter().zip(ibv.iter()).map(|(c, b)| if b.abs() > 1e-15 { c / b } else { 0.0 }).collect();
                    put(&mut m, "hfe_1m", y_at(&icv, &hfe, 1e-3));
                    put(&mut m, "hfe_10m", y_at(&icv, &hfe, 1e-2));
                    put(&mut m, "hfe_1", y_at(&icv, &hfe, 1.0));
                }
            }
            if let Some(p) = plots.get(1) {
                if let Some(ic) = p.get("i(vce)") {
                    let icv: Vec<f64> = ic.iter().map(|x| -x * s).collect();
                    let vce: Vec<f64> = p.x.iter().map(|x| x * s).collect();
                    let i5 = y_at(&vce, &icv, 5.0);
                    let i10 = y_at(&vce, &icv, 10.0);
                    put(&mut m, "ic_ib100u_5v", i5);
                    if let (Some(a), Some(b)) = (i5, i10) {
                        if b > a {
                            put(&mut m, "vaf_est", Some(a / ((b - a) / 5.0) - 5.0));
                        }
                    }
                }
            }
        }
        Class::Mos { pch, vdmos } => {
            let s = if pch { -1.0 } else { 1.0 };
            if let Some(p) = plots.first() {
                if let Some(id) = p.get("i(vds)") {
                    let i: Vec<f64> = id.iter().map(|x| -x * s).collect();
                    let vg: Vec<f64> = p.x.iter().map(|x| x * s).collect();
                    // a leakage that is small against the maximum (a fitted body diode with IS = 1 mA: Symmetry / MODPEX cards) is
                    // not part of the channel current: the threshold is where the current rises 250 uA / 10 uA above it
                    let imax = i.iter().cloned().fold(f64::MIN, f64::max);
                    let base = i.first().copied().filter(|b| *b > 0.0 && *b < 0.01 * imax).unwrap_or(0.0);
                    let ich: Vec<f64> = i.iter().map(|x| x - base).collect();
                    put(&mut m, if vdmos { "vth_250u" } else { "vth_10u" }, x_at(&vg, &ich, if vdmos { 250e-6 } else { 10e-6 }));
                    put(&mut m, "id_max_vgs", i.last().copied());
                    // a depletion part is on at 0 V gate, inside the sweep
                    if vg.first().is_some_and(|v| *v < -1e-9) {
                        put(&mut m, "id_0", y_at(&vg, &i, 0.0));
                    }
                }
            }
            if let Some(p) = plots.get(1) {
                if let Some(id) = p.get("i(vds)") {
                    let i: Vec<f64> = id.iter().map(|x| -x * s).collect();
                    let vd: Vec<f64> = p.x.iter().map(|x| x * s).collect();
                    if let Some(i1) = y_at(&vd, &i, 0.1) {
                        if i1 > 0.0 {
                            put(&mut m, "rds_on", Some(0.1 / i1));
                        }
                    }
                    if let (Some(half), Some(full)) = (y_at(&vd, &i, 0.5), y_at(&vd, &i, 1.0).filter(|x| *x > 0.0)) {
                        put(&mut m, "half_share", Some(half / full));
                    }
                }
            }
        }
        Class::Jfet { pch } => {
            let s = if pch { -1.0 } else { 1.0 };
            if let Some(p) = plots.first() {
                if let Some(id) = p.get("i(vds)") {
                    let i: Vec<f64> = id.iter().map(|x| -x * s).collect();
                    let vg: Vec<f64> = p.x.iter().map(|x| x * s).collect();
                    let idss = i.last().copied();
                    put(&mut m, "idss", idss);
                    if let Some(i0) = idss {
                        put(&mut m, "vgs_off", x_at(&vg, &i, 0.01 * i0));
                    }
                }
            }
        }
        _ => {}
    }
    m
}

/// The sweep the engine is compared on for one bench whose ngspice plot is `p`: the bench's own
/// sweep, or the grid the ngspice plot actually has when the benches ran relaxed (relax level 3 runs
/// a 4x coarser sweep; a split sweep is joined at its split point). Comparing by index across two
/// different grids compares different voltages: the 201-point reverse bench against the 51-point
/// coarse plot read 1.33e-9 A at -33.75 V (our 50th point) against 0.340 A at -135 V (ngspice's
/// breakdown), a 1e6 deviation on a plain diode.
fn compared_sweep(p: &Plot, start: f64, stop: f64, step: f64) -> (f64, f64, f64) {
    let n = p.x.len();
    if n >= 2 {
        let st = (p.x[n - 1] - p.x[0]) / (n - 1) as f64;
        let uniform = st != 0.0 && p.x.iter().enumerate().all(|(k, &x)| (x - (p.x[0] + st * k as f64)).abs() <= 1e-6 * st.abs().max(1.0));
        if uniform {
            return (p.x[0], p.x[n - 1], st);
        }
    }
    (start, stop, step)
}

/// Run our engine on the benches with the mapped part and compare against the ngspice plots
/// point by point with the verification tolerances (V: 1e-6 V or 1e-6 rel, I: 1e-9 A or 1e-6 rel).
pub fn engine_compare(class: Class, benches: &[Bench], plots: &[Plot], mp: &Mapped) -> EngineCmp {
    let mut c = EngineCmp::default();
    let variant = mp.variant.as_deref().filter(|v| *v != "4pin");
    let pins = engine_pins(class);
    for (b, p) in benches.iter().zip(plots.iter()) {
        let json = b.bsc(&mp.ty, variant, &mp.params, &pins);
        let circ = match bs_engine::load(&json.to_string()) {
            Ok(c) => c,
            Err(d) => {
                c.worst = f64::MAX;
                c.at = format!("{}: engine rejected the bench: {}", b.name, d.first().map(|x| x.message.clone()).unwrap_or_default());
                return c;
            }
        };
        let bench::Ana::Dc { src, start, stop, step } = &b.ana else { continue };
        // compare at the points the ngspice plot was actually solved on
        let (start, stop, step) = compared_sweep(p, *start, *stop, *step);
        let o = bs_engine::analysis::SimOptions { reltol: b.reltol, ..Default::default() };
        let w = match bs_engine::analysis::dc_sweep_with(&circ, src, start, stop, step, &o) {
            Ok(w) => w,
            Err(d) => {
                c.worst = f64::MAX;
                c.at = format!("{}: engine failed: {}", b.name, d.first().map(|x| x.message.clone()).unwrap_or_default());
                return c;
            }
        };
        for (ng_name, our_name, unit) in compared(b) {
            let (Some(ref_v), Some(ours)) = (p.get(&ng_name), w.get(&our_name)) else { continue };
            let n = ref_v.len().min(ours.values.len());
            for k in 0..n {
                let (a, r) = (ours.values[k], ref_v[k]);
                let err = (a - r).abs();
                let (abs_tol, rel): (f64, f64) = if unit == "V" { (1e-6, 1e-6) } else { (1e-9, 1e-6) };
                let tol = abs_tol.max(rel * r.abs());
                let ratio = err / tol;
                if unit == "V" {
                    c.max_dv = c.max_dv.max(err);
                } else {
                    c.max_di = c.max_di.max(err);
                }
                if ratio > c.worst {
                    c.worst = ratio;
                    c.at = format!("{}: {} at {}={} (ours {:.6e}, ngspice {:.6e})", b.name, our_name, src, crate::text::fmt_num(w.t.get(k).copied().unwrap_or(0.0)), a, r);
                }
            }
        }
    }
    c.pass = c.worst <= 1.0;
    c
}

impl Worker {
    pub(crate) fn take_plots(&mut self) -> Option<Vec<Plot>> {
        self.last_plots.take()
    }
}

/// The catalog entry's pins as role letters (`B E C`: the model audit settled the node order from a header pin list, the
/// subcircuit body or a bench) name the subcircuit nodes that the header calls `1 2 3`. Returns them when they are a
/// complete role set: every pin a role letter, or one each of C B E / D G S among other pin names (`E C B 12`, a MOSFET with
/// thermal pins `D G S Tj Tcase`) and the same count as the subcircuit header.
pub fn settled_pins(entry_pins: &[String], header_pins: &[String]) -> Option<Vec<String>> {
    if entry_pins.is_empty() || entry_pins.len() != header_pins.len() || entry_pins == header_pins {
        return None;
    }
    let up: Vec<String> = entry_pins.iter().map(|p| p.to_ascii_uppercase()).collect();
    let all_roles = up.iter().all(|p| matches!(p.as_str(), "C" | "B" | "E" | "D" | "G" | "S" | "A" | "K"));
    let once = |r: &str| up.iter().filter(|p| p.as_str() == r).count() == 1;
    if all_roles || (once("C") && once("B") && once("E")) || (once("D") && once("G") && once("S")) {
        Some(entry_pins.to_vec())
    } else {
        None
    }
}

/// Discrete parts modelled as subcircuits (Diodes Inc zeners, vendor power MOSFETs, ...):
/// (class, role of each subckt pin as an index into the class bench node order).
pub fn discrete_subckt_class(kind: &str, pins: &[String]) -> Option<(Class, Vec<Option<usize>>)> {
    let low: Vec<String> = pins.iter().map(|p| p.to_ascii_lowercase()).collect();
    let find = |names: &[&str]| {
        low.iter().position(|p| names.contains(&p.as_str())).or_else(|| {
            // numbered copies: d1 / d2 (dual MOSFETs: the first one), g1, s1
            low.iter().position(|p| names.iter().any(|n| p.strip_prefix(n).map(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_digit())).unwrap_or(false)))
        }).or_else(|| {
            // long names: drainin, gate_int, source1 ...
            low.iter().position(|p| names.iter().any(|n| n.len() >= 4 && p.starts_with(n)))
        })
    };
    match kind {
        "diode" | "zener" | "schottky" | "led" if pins.len() == 2 => {
            let a = find(&["a", "anode", "an", "p", "+"]);
            let k = find(&["k", "c", "cathode", "kat", "n", "-"]);
            let perm = match (a, k) {
                (Some(0), _) | (_, Some(1)) | (None, None) => vec![Some(0), Some(1)],
                _ => vec![Some(1), Some(0)],
            };
            Some((Class::Diode, perm))
        }
        "nmos" | "pmos" if pins.len() >= 3 => {
            let d = find(&["d", "drain", "dr"]);
            let g = find(&["g", "gate", "gt"]);
            let s = find(&["s", "source", "src", "sr"]);
            let mut perm = vec![None; pins.len()];
            match (d, g, s) {
                (Some(d), Some(g), Some(s)) => {
                    perm[d] = Some(0);
                    perm[g] = Some(1);
                    perm[s] = Some(2);
                }
                _ => {
                    perm[0] = Some(0);
                    perm[1] = Some(1);
                    perm[2] = Some(2);
                }
            }
            Some((Class::Mos { pch: kind == "pmos", vdmos: true }, perm))
        }
        "npn" | "pnp" if pins.len() >= 3 => {
            let mut c = find(&["c", "collector", "col"]);
            let mut b = find(&["b", "base"]);
            let mut e = find(&["e", "emitter", "emi", "emtr"]);
            // digital (bias-resistor) transistors: In = base, Out = collector, Gnd = emitter
            if (c, b, e) == (None, None, None) {
                c = find(&["out", "output"]);
                b = find(&["in", "input"]);
                e = find(&["gnd", "ground", "com"]);
            }
            let mut perm = vec![None; pins.len()];
            match (c, b, e) {
                (Some(c), Some(b), Some(e)) => {
                    perm[c] = Some(0);
                    perm[b] = Some(1);
                    perm[e] = Some(2);
                }
                _ => {
                    perm[0] = Some(0);
                    perm[1] = Some(1);
                    perm[2] = Some(2);
                }
            }
            Some((Class::Bjt { pnp: kind == "pnp" }, perm))
        }
        "jfet" if pins.len() == 3 => Some((Class::Jfet { pch: false }, vec![Some(0), Some(1), Some(2)])),
        _ => None,
    }
}

fn class_word(c: Class) -> &'static str {
    match c {
        Class::Mos { pch: false, .. } => "as N-channel",
        Class::Mos { pch: true, .. } => "as P-channel",
        Class::Bjt { pnp: false } => "as NPN",
        Class::Bjt { pnp: true } => "as PNP",
        Class::Jfet { pch: false } => "as N-JFET",
        Class::Jfet { pch: true } => "as P-JFET",
        _ => "as diode",
    }
}

/// Why a MOSFET subcircuit passed: its DC sweeps were run as transient ramps.
/// `Outcome::hang` / `Job::skip` marker: a MOSFET subcircuit's DC sweeps killed the worker (timeout) or ran away; the rerun starts with the
/// transient ramp.
pub const HANG_RAMP: &str = "ramp-first";
/// The transient ramp itself hung the worker: the rerun goes on with the other drives and pin orders without it.
pub const HANG_NORAMP: &str = "no-ramp";

const RAMP_NOTE: &str = "Passes with the DC sweeps run as a slow transient ramp (the DC sweep jumped to a non-physical operating point or did not converge).";

/// Thermal boundary pins of vendor electro-thermal models (volts = °C): Infineon `Tcase`,
/// `Tsolder_joint`, `Tamb`, ... The junction node (`Tj`) is an output and stays on 1 MΩ.
pub fn is_thermal_boundary_pin(p: &str) -> bool {
    let p = p.to_ascii_lowercase().replace(['_', '-'], "");
    matches!(p.as_str(), "tcase" | "tc" | "tamb" | "ta" | "temp" | "tref" | "case" | "tsj" | "tsp" | "ts" | "tb" | "th" | "ths")
        || ["tcase", "tamb", "tsolder", "tboard", "tpcb", "theat", "tsink", "tambient", "tlead", "tmb"].iter().any(|k| p.starts_with(k))
}

/// Junction-temperature output pins of electro-thermal models (`Tj`, `Tjunction`, `TJ_node`): volts = °C.
pub fn is_thermal_junction_pin(p: &str) -> bool {
    let p = p.to_ascii_lowercase().replace(['_', '-'], "");
    p == "tj" || p == "tjunction" || p == "tjct" || p == "tjn"
}

/// Re-target a discrete bench at a subcircuit: the DUT node list follows the subckt pin order,
/// unused pins get 1 MΩ to ground.
pub fn remap_bench(b: &Bench, perm: &[Option<usize>], pins: &[String]) -> Bench {
    remap_bench_held(b, perm, pins, false)
}

/// `remap_bench`; with `hold_junction` the junction pin (`Tj`) is also held at the 25 °C of the case. The first try leaves it to
/// the model (1 MΩ to ground, self-heating through the model's own thermal network); models whose thermal feedback runs away
/// from the zero start (ST rev 3 power MOSFETs: `out of range for *` in the power sources) are rerun with the junction held.
pub fn remap_bench_held(b: &Bench, perm: &[Option<usize>], pins: &[String], hold_junction: bool) -> Bench {
    let mut out = b.clone();
    let mut extra = vec![];
    let mut tcase = false;
    for e in out.els.iter_mut() {
        if let crate::bench::El::Dut { nodes } = e {
            let class_nodes = nodes.clone();
            let mut n2 = vec![];
            for (i, p) in perm.iter().enumerate() {
                match p.and_then(|k| class_nodes.get(k).cloned()) {
                    Some(n) => n2.push(n),
                    None => {
                        let pn = pins.get(i).map(|s| s.to_ascii_lowercase()).unwrap_or_default();
                        if is_thermal_boundary_pin(&pn) || (hold_junction && is_thermal_junction_pin(&pn)) {
                            // thermal pins of vendor power models (Infineon Tj/Tcase): case at 25 °C
                            if !tcase {
                                extra.push(crate::bench::El::V { name: "VTCASE".into(), p: "bstc".into(), n: "0".into(), src: crate::bench::Src::Dc(25.0) });
                                tcase = true;
                            }
                            n2.push("bstc".into());
                            continue;
                        }
                        let n = format!("bsx{i}");
                        extra.push(crate::bench::El::R { name: format!("RX{i}"), a: n.clone(), b: "0".into(), r: 1e6 });
                        n2.push(n);
                    }
                }
            }
            *nodes = n2;
        }
    }
    out.els.extend(extra);
    out
}

impl Worker {
    /// The saturation bench of a BJT (`bench::bjt_sat`) on the side: VCE(sat) at Ic ~ 1 A / Ib = 100 mA and the gain at
    /// Ib = 10 mA. A failed run gives no measurements and never fails the part.
    #[allow(clippy::too_many_arguments)]
    fn bjt_sat_extras(&mut self, deck: &Deck, conv: &crate::convert::Converted, status: &str, remap: Option<(&[Option<usize>], &[String])>, prefix: char, name: &str, pnp: bool) -> BTreeMap<String, f64> {
        if self.dead {
            return BTreeMap::new();
        }
        let mut b = crate::bench::bjt_sat(pnp);
        if let Some((perm, pins)) = remap {
            b = remap_bench(&b, perm, pins);
        }
        b.reltol = 1e-4;
        let (d, mode) = if status == "converted" { (&conv.deck, Mode::Native) } else { (deck, Mode::Ltpsa) };
        match self.run_benches(d, &[b], prefix, name, mode) {
            Ok(plots) => plots.first().map(crate::bench::bjt_sat_measures).unwrap_or_default(),
            Err(_) => BTreeMap::new(),
        }
    }

    /// A MOSFET subcircuit whose DC sweeps do not converge or give a curve that is not a MOSFET's: the benches again with every grounded
    /// source sweep run as a slow transient ramp (`bench::ramp_bench`). Raw text first, then the converted deck. Measures and status
    /// when the ramp curves pass the class check.
    fn discrete_ramp(&mut self, deck: &Deck, conv: &crate::convert::Converted, benches: &[Bench], name: &str, cl: Class, drive: crate::bench::MosDrive) -> Option<(BTreeMap<String, f64>, &'static str)> {
        let mut rb = vec![];
        let mut axes: Vec<Option<(String, f64)>> = vec![];
        for b in benches {
            match crate::bench::ramp_bench(b, 100e-6) {
                Some((nb, node)) => {
                    let dir = match &b.ana {
                        crate::bench::Ana::Dc { start, stop, .. } => stop - start,
                        _ => 1.0,
                    };
                    rb.push(nb);
                    axes.push(Some((node, dir)));
                }
                None => {
                    rb.push(b.clone());
                    axes.push(None);
                }
            }
        }
        if axes.iter().all(|a| a.is_none()) {
            return None;
        }
        let mut modes: Vec<(&Deck, Mode, &'static str)> = vec![(deck, Mode::Ltpsa, "works")];
        if conv.unsupported().is_none() {
            modes.push((&conv.deck, Mode::Native, "converted"));
        }
        for (d, mode, status) in modes {
            if self.dead {
                return None;
            }
            let plots = match self.run_benches(d, &rb, 'X', name, mode) {
                Ok(p) => p,
                Err((b, f, _)) => {
                    crate::ic::debug_log(format!("ramp {name} {mode:?}: {b} bench failed: {}", crate::parse::shorten(&f.message, 200)));
                    continue;
                }
            };
            let plots: Vec<Plot> = plots.into_iter().zip(axes.iter()).map(|(p, a)| match a {
                Some((node, dir)) => crate::bench::ramp_plot(&p, node, *dir).unwrap_or(p),
                None => p,
            }).collect();
            let m = discrete_measures(cl, &plots);
            match crate::bench::discrete_sane_drive(cl, &m, &plots, drive) {
                Ok(()) => return Some((m, status)),
                Err(why) => crate::ic::debug_log(format!("ramp {name} {mode:?}: {why}")),
            }
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    fn validate_discrete_subckt(&mut self, job: &Job, lib: &Library, deck: &Deck, conv: &crate::convert::Converted, xc: (Class, Vec<Option<usize>>), name: &str, pins: &[String]) -> Outcome {
        let (class, perm) = xc;
        let saved_timeout = self.timeout;
        self.timeout = self.timeout.max(Duration::from_secs(30));
        let o = self.validate_discrete_subckt_inner(job, lib, deck, conv, class, perm, name, pins);
        self.timeout = saved_timeout;
        o
    }

    #[allow(clippy::too_many_arguments)]
    fn validate_discrete_subckt_inner(&mut self, job: &Job, lib: &Library, deck: &Deck, conv: &crate::convert::Converted, class: Class, perm: Vec<Option<usize>>, name: &str, pins: &[String]) -> Outcome {
        use crate::bench::MosDrive;
        let t0 = Instant::now();
        // the catalog kind can have the wrong polarity (P-channel parts filed under nmos): try both
        let polarities = |perm: &Vec<Option<usize>>| -> Vec<(Class, Vec<Option<usize>>)> {
            match class {
                Class::Jfet { .. } => vec![(Class::Jfet { pch: false }, perm.clone()), (Class::Jfet { pch: true }, perm.clone())],
                Class::Mos { pch, vdmos } => vec![(Class::Mos { pch, vdmos }, perm.clone()), (Class::Mos { pch: !pch, vdmos }, perm.clone())],
                Class::Bjt { pnp } => vec![(Class::Bjt { pnp }, perm.clone()), (Class::Bjt { pnp: !pnp }, perm.clone())],
                // numbered 2-pin diode macros: anode first is a guess, the other orientation is tried too
                Class::Diode if perm.len() == 2 => vec![(Class::Diode, perm.clone()), (Class::Diode, vec![perm[1], perm[0]])],
                c => vec![(c, perm.clone())],
            }
        };
        // gate drives: the standard 10 V, then 15 / 20 V (SiC), the voltage a PDK cell is rated for, depletion mode
        let mut drives: Vec<(&'static str, MosDrive)> = vec![("", MosDrive::STANDARD)];
        if class == Class::Diode {
            drives.push(("1 kV reverse sweep", MosDrive::HIGH_VOLTAGE));
        }
        if let Class::Mos { .. } = class {
            drives.push(("15 V gate drive", MosDrive::MID));
            drives.push(("20 V gate drive", MosDrive::HIGH));
            drives.push(("low-voltage drive (4.5 V gate, 4.5 V drain)", MosDrive::LOW));
            if let Some(d) = crate::bench::rated_drive(name) {
                drives.push(("rated gate drive", d));
            }
            drives.push(("depletion mode", MosDrive::DEPLETION));
        }
        // transistor pins: the names or the position decide first; when nothing behaves, any order of the first
        // three pins that names do not settle (vendor pin lists that disagree with the instance line)
        let mut perms: Vec<Vec<Option<usize>>> = vec![perm.clone()];
        if matches!(class, Class::Bjt { .. } | Class::Mos { .. }) && pins.len() >= 3 && pins.len() <= 6 {
            let n = pins.len();
            let mut others = vec![];
            for a in 0..n.min(3) {
                for b in 0..n.min(3) {
                    for c in 0..n.min(3) {
                        if a != b && b != c && a != c {
                            let mut p = vec![None; n];
                            p[a] = Some(0);
                            p[b] = Some(1);
                            p[c] = Some(2);
                            if !perms.contains(&p) {
                                others.push(p);
                            }
                        }
                    }
                }
            }
            perms.extend(others);
        }
        let mut first: Option<Outcome> = None;
        let mut tried: Vec<String> = vec![];
        let attempts = crate::bench::mos_attempts(drives.len(), perms.len(), matches!(class, Class::Mos { .. }));
        let mut n_run = 0usize;
        let mut cut_short = false;
        // a pin the header calls VTEMP (`*20=DRAIN 10=GATE 30=SOURCE 50=VTEMP`, Fairchild PSpice cards) is the junction temperature in °C
        // as volts: held at 25 like the case pins, not left open (open reads as -25 °C and the card conducts at Vgs = 0)
        let vtemp: Vec<usize> = match lib.subckts.iter().find(|s| s.name.eq_ignore_ascii_case(name) && s.parent.is_none()) {
            Some(sc) if matches!(class, Class::Mos { .. }) => {
                let mut c = crate::ic::header_comments(lib, sc.file, sc.line);
                c.extend(crate::ic::body_comments(lib, sc.file, sc.line));
                crate::ic::vtemp_pin_indices(&c, pins)
            }
            _ => vec![],
        };
        let pins_b: Vec<String> = pins.iter().enumerate().map(|(i, p)| if vtemp.contains(&i) { "Tcase".to_string() } else { p.clone() }).collect();
        // a ramp that hung the worker in an earlier try is not repeated (`HANG_NORAMP`)
        let mut ramp_tried = self.skip.iter().any(|k| k == HANG_NORAMP);
        let ramp_first = self.skip.iter().any(|k| k == HANG_RAMP);
        for (di, pi) in attempts {
            if n_run > 0 && (t0.elapsed() > Duration::from_secs(60) || self.dead) {
                cut_short = true;
                break;
            }
            let (dlabel, drive) = drives[di];
            for (cl, perm) in polarities(&perms[pi]) {
                let has_tj = pins.iter().any(|p| is_thermal_junction_pin(p));
                let mut hold = self.hold_tj;
                let (benches, mut o) = loop {
                    let benches: Vec<Bench> = crate::bench::discrete_subckt_drive(cl, drive)
                        .iter()
                        .map(|b| {
                            let mut b = remap_bench_held(b, &perm, &pins_b, hold);
                            b.reltol = 1e-4;
                            // vendor subcircuits (thermal networks, ABM) are slow per point: coarser sweeps
                            if let crate::bench::Ana::Dc { step, .. } = &mut b.ana {
                                *step *= 2.5;
                            }
                            b
                        })
                        .collect();
                    // second try of a part whose DC sweeps hung or ran away in a worker (see `HANG_RAMP`): the ramp first
                    if ramp_first && !ramp_tried && matches!(cl, Class::Mos { .. }) && !self.dead {
                        ramp_tried = true;
                        let ramped = self.discrete_ramp(deck, conv, &benches, name, cl, drive);
                        if self.dead && ramped.is_none() {
                            // the ramp killed the worker: the pool starts over without it
                            self.hang = Some(HANG_NORAMP.to_string());
                            return Outcome::broken(job, "The transient ramp of the DC sweeps ran into the time limit.", "");
                        }
                        if let Some((m2, st)) = ramped {
                            let mut o2 = Outcome { id: job.id.clone(), mpn: job.mpn.clone(), status: st.into(), m: m2, ..Default::default() };
                            if st == "converted" {
                                o2.rules = conv.rules.keys().cloned().collect();
                            }
                            o2.reason = RAMP_NOTE.to_string();
                            o2.fit_figures(&job.kind, cl, drive, &perm);
                            return o2;
                        }
                    }
                    let o = self.run_status(job, lib, deck, conv, &benches, 'X', name, None);
                    n_run += 1;
                    if o.status == "broken" && has_tj && !hold && !self.dead {
                        hold = true;
                        continue;
                    }
                    break (benches, o);
                };
                if hold && o.status != "broken" && o.status != "encrypted" {
                    o.reason = if o.reason.is_empty() { "Passes with the junction-temperature pin held at 25 °C.".to_string() } else { format!("{} Passes with the junction-temperature pin held at 25 °C.", o.reason) };
                }
                let label = |why: &str| -> String {
                    let mut l = class_word(cl).to_string();
                    if !dlabel.is_empty() {
                        l = format!("{l}, {dlabel}");
                    }
                    if pi > 0 {
                        l = format!("{l}, pins {}", perm.iter().enumerate().filter_map(|(i, p)| p.map(|k| format!("{}={}", ["1st", "2nd", "3rd"][k], pins[i]))).collect::<Vec<_>>().join(" "));
                    }
                    format!("{l}: {why}")
                };
                if o.status == "broken" || o.status == "encrypted" {
                    if o.status == "broken" && self.dead && matches!(cl, Class::Mos { .. }) && !ramp_first && self.hang.is_none() {
                        self.hang = Some(HANG_RAMP.to_string());
                    }
                    // the DC sweep does not converge: the same benches as a transient ramp (see `discrete_ramp`)
                    if o.status == "broken" && self.last_fail_kind == "run" && matches!(cl, Class::Mos { .. }) && !ramp_tried && !self.dead {
                        ramp_tried = true;
                        let ramped = self.discrete_ramp(deck, conv, &benches, name, cl, drive);
                        if self.dead && ramped.is_none() && self.hang.is_none() {
                            self.hang = Some(HANG_NORAMP.to_string());
                        }
                        if let Some((m2, st)) = ramped {
                            let mut o2 = Outcome { id: job.id.clone(), mpn: job.mpn.clone(), status: st.into(), m: m2, ..Default::default() };
                            if st == "converted" {
                                o2.rules = conv.rules.keys().cloned().collect();
                            }
                            o2.reason = RAMP_NOTE.to_string();
                            o2.fit_figures(&job.kind, cl, drive, &perm);
                            return o2;
                        }
                    }
                    if first.is_none() {
                        return o;
                    }
                    if di == 0 && pi == 0 {
                        tried.push(label(&crate::parse::shorten(&o.reason, 200)));
                    }
                    if self.dead {
                        break;
                    }
                    continue;
                }
                let Some(plots) = self.last_plots.take() else { return o };
                o.m = discrete_measures(cl, &plots);
                let mut sane = crate::bench::discrete_sane_drive(cl, &o.m, &plots, drive);
                // the DC sweep gives a curve that is not a MOSFET's although the part may be one (a sweep that jumped to another operating
                // point of the equations, a junction pin the sweep left at zero): the same benches as a transient ramp
                if let Err(why) = &sane {
                    crate::ic::debug_log(format!("discrete {name} drive {dlabel:?} pins {pi}: sane Err ({why}); ramp_tried {ramp_tried} dead {}", self.dead));
                }
                if sane.is_err() && matches!(cl, Class::Mos { .. }) && self.dead && !ramp_first {
                    // the worker is gone (a DC sweep ran into the time limit): the pool reruns the part with the ramp first
                    self.hang = Some(HANG_RAMP.to_string());
                }
                if sane.is_err() && matches!(cl, Class::Mos { .. }) && !ramp_tried && !self.dead {
                    ramp_tried = true;
                    let ramped = self.discrete_ramp(deck, conv, &benches, name, cl, drive);
                    if self.dead && ramped.is_none() && self.hang.is_none() {
                        self.hang = Some(HANG_NORAMP.to_string());
                    }
                    if let Some((m2, st)) = ramped {
                        o.m = m2;
                        o.status = st.into();
                        if st == "converted" {
                            o.rules = conv.rules.keys().cloned().collect();
                        }
                        o.reason = RAMP_NOTE.to_string();
                        sane = Ok(());
                    }
                }
                // the raw vendor text ran but gave a curve that is not physical (a point that did not converge: 1.6e8 A, Infineon
                // OptiMOS L1 cards): the converted deck gets many of them right
                if let Err(w) = &sane {
                    if o.status == "works" && w.contains("not physical") && conv.unsupported().is_none() && !self.dead {
                        if let Ok(p2) = self.run_benches(&conv.deck, &benches, 'X', name, Mode::Native) {
                            let m2 = discrete_measures(cl, &p2);
                            if crate::bench::discrete_sane_drive(cl, &m2, &p2, drive).is_ok() {
                                o.m = m2;
                                o.status = "converted".into();
                                o.rules = conv.rules.keys().cloned().collect();
                                sane = Ok(());
                            }
                        }
                    }
                }
                if let Class::Bjt { pnp } = cl {
                    let x = self.bjt_sat_extras(deck, conv, &o.status, Some((&perm, pins)), 'X', name, pnp);
                    o.m.extend(x);
                    // Darlington macro models and bias-resistor transistors shunt the 100 uA of the gain bench through their
                    // base-emitter resistors: gain at 10 mA behind that network is a working transistor
                    if sane.is_err() && crate::bench::bjt_conducts_behind_network(&o.m) {
                        sane = Ok(());
                    }
                    if sane.is_ok() {
                        sane = crate::bench::bjt_sat_sane(&o.m);
                    }
                }
                if let Err(why) = sane {
                    // the first drive and pin order give the reason; the others only need to say they were tried
                    if di == 0 && pi == 0 {
                        tried.push(label(&why));
                    }
                    o.reason = tried.join("; ");
                    if first.is_none() {
                        first = Some(o);
                    }
                    continue;
                }
                o.fit_figures(&job.kind, cl, drive, &perm);
                if o.fit.is_none() && !o.reason.starts_with(crate::ic::discrete::IGBT_REASON) {
                    o.reason = format!("Runs. The {} bench measurements were not enough for a live-view fit (pins {}).", cl.words(), pins.join(" "));
                }
                if di > 0 || pi > 0 {
                    // how it passed, for the status record (pinmap in the fit carries the pin order)
                    let how = format!("{}{}", if dlabel.is_empty() { String::new() } else { dlabel.to_string() }, if pi > 0 { format!("{}pins reordered", if dlabel.is_empty() { "" } else { ", " }) } else { String::new() });
                    if o.reason.is_empty() {
                        o.reason = format!("Passes with {how}.");
                    } else {
                        o.reason = format!("{} Passes with {how}.", o.reason);
                    }
                }
                return o;
            }
        }
        let mut o = first.unwrap_or_else(|| Outcome::broken(job, "No bench ran.", ""));
        // runs, but no MOSFET behaviour with the junction pin left to the model: once more with it held at 25 °C
        if (o.status == "works" || o.status == "converted") && !self.hold_tj && !self.dead && matches!(class, Class::Mos { .. }) && pins.iter().any(|p| is_thermal_junction_pin(p)) {
            self.hold_tj = true;
            let o2 = self.validate_discrete_subckt_inner(job, lib, deck, conv, class, perm.clone(), name, pins);
            self.hold_tj = false;
            if o2.status == "works" || o2.status == "converted" {
                return o2;
            }
        }
        if o.status == "works" || o.status == "converted" {
            // it runs, but the class bench does not show the device behaviour: not a pass
            let cut = if cut_short { ", stopped at the time limit" } else { "" };
            let others = format!(" ({} bench variants: {} gate drives x {} pin orders x polarities{cut})", n_run, drives.len(), perms.len());
            let why = if tried.is_empty() { o.reason.clone() } else { tried.join("; ") };
            o.reason = format!("Runs ({}), but does not behave like a {} with pins {}: {}{others}.", o.status, job.kind, pins.join(" "), why);
            o.status = "broken".into();
            o.fit = None;
        }
        o
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only a pin with a digital output on it leaves node 0: a ground pin the gates never drive (UC3843) stays there.
    #[test]
    fn digital_output_pins_are_told_from_the_others() {
        let deck = |t: &str| Deck { lines: t.lines().map(String::from).collect(), ..Default::default() };
        let of = |t: &str, root: &str| digital_output_pins(&deck(t), root);
        // a gate behind an analog output stage, its bridges read against the ground pin
        let chip = ".subckt chip in out gnd\nbn n 0 V=v(in)-v(gnd)\na1 [n] [d] ad\na2 [d ~d] q nd\na3 [q] [m] da\nb1 out gnd I=v(m)\n.model ad adc_bridge\n.model nd d_nand(rise_delay=1n)\n.model da dac_bridge(out_low=0)\n.ends";
        assert_eq!(of(chip, "CHIP"), [false, false, false]);
        // the gate drives the pin, straight and through a block, also with a port written %d(net)
        let gate = ".subckt inv A Y\na1 a y ls\n.model ls d_inverter(fall_delay=8n)\n.ends\n.subckt two a y z gnd\nx1 a y inv\nx2 y w inv PARAMS: t=1\nr1 w z 1\n.ends\n.subckt mod a y\na1 %d(a) %d(y) ls\n.model ls d_buffer\n.ends";
        assert_eq!(of(gate, "inv"), [false, true]);
        assert_eq!(of(gate, "two"), [false, true, false, false]);
        assert_eq!(of(gate, "mod"), [false, true]);
        // a flip-flop drives its last two ports, a counter its last bracket
        let ff = ".subckt ff d c s r q qn\na1 d c s r q qn m\n.model m d_dff\n.ends\n.subckt cnt en c a b\na1 [en] c NULL [a b] m2\n.model m2 d_state(state_file=\"x\")\n.ends";
        assert_eq!(of(ff, "ff"), [false, false, false, false, true, true]);
        assert_eq!(of(ff, "cnt"), [false, false, true, true]);
        // PSpice gates, one with a parameter behind its models
        let u = ".subckt u8 a b y1 y2 vcc gnd\nu1 nanda(2,2) vcc gnd a b b a y1 y2 t0 io IO_LEVEL=0\n.ends\n.subckt uff p c k q n v g\nu1 dff(1) v g p c k a q n t0 io\n.ends";
        assert_eq!(of(u, "u8"), [false, false, true, true, false, false]);
        assert_eq!(of(u, "uff"), [false, false, false, true, true, false, false]);
        let d = deck(chip);
        assert_eq!(dut_lines(&d, &["p".into(), "q".into(), "0".into()], "chip"), ["XDUT p q 0 chip"]);
        assert_eq!(dut_lines(&deck(gate), &["0".into(), "0".into()], "inv"), ["RGNDBENCH gnd_bench 0 1e-6", "XDUT 0 gnd_bench inv"]);
    }

    #[test]
    fn mos_threshold_is_read_above_a_small_leakage() {
        // P-channel card with a 0.9 mA reverse leakage through its fitted body diode: the bare 10 uA crossing never happens
        let mut p = Plot::default();
        p.x = vec![0.0, -1.0, -2.0, -3.0, -4.0];
        // i(vds) is the current out of the drain supply: negative of the drain current for a P-channel (drain below source)
        p.v.insert("i(vds)".into(), vec![9e-4, 9.0e-4 + 1e-6, 9e-4 + 2e-3, 9e-4 + 0.05, 0.1]);
        let m = discrete_measures(Class::Mos { pch: true, vdmos: false }, &[p.clone()]);
        let v = m.get("vth_10u").copied().expect("threshold found above the leakage");
        assert!(v > 1.0 && v < 2.0, "{m:?}");
        // without a leakage nothing changes
        p.v.insert("i(vds)".into(), vec![0.0, 1e-9, 2e-3, 0.05, 0.1]);
        let m = discrete_measures(Class::Mos { pch: true, vdmos: false }, &[p]);
        let v = m.get("vth_10u").copied().unwrap();
        assert!(v > 1.0 && v < 2.0, "{m:?}");
    }

    /// A MOSFET subcircuit rerun with the ramp first (`HANG_RAMP`) passes through the transient ramp of the DC sweeps; the junction-temperature
    /// pin and a `VTEMP` pin of the header are held at 25 °C.
    #[test]
    fn mosfet_subcircuit_passes_as_a_transient_ramp() {
        bs_ngspice::require_ngspice!();
        let dir = std::env::temp_dir().join(format!("bs-models-ramp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("m.lib");
        std::fs::write(&f, ".subckt MX d g s
M1 d g s s NM
RDS d s 10Meg
.model NM NMOS(LEVEL=1 VTO=2 KP=2)
.ends
").unwrap();
        let mk = |skip: Vec<String>| Job { id: "m".into(), mpn: "MX".into(), kind: "nmos".into(), ty: "subckt".into(), path: f.clone(), line: 1, pins: vec![], raw_failed: None, relax: 0, skip };
        let o = Worker::new(vec![]).validate(&mk(vec![HANG_RAMP.to_string()]));
        assert_eq!(o.status, "works", "{o:?}");
        assert!(o.reason.contains("transient ramp"), "{o:?}");
        let vth = o.m["vth_250u"];
        assert!(vth > 1.8 && vth < 2.6, "{:?}", o.m);
        // without the marker the plain DC sweeps pass as before
        let o = Worker::new(vec![]).validate(&mk(vec![]));
        assert_eq!(o.status, "works", "{o:?}");
        assert!(!o.reason.contains("transient ramp"), "{o:?}");
    }

    #[test]
    fn diode_card_is_exact_and_matches_ngspice() {
        bs_ngspice::require_ngspice!();
        let dir = std::env::temp_dir().join(format!("bs-models-d-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("d.lib");
        std::fs::write(&f, "* d\n.MODEL  D1N4148  D (IS=2.52n RS=.568 N=1.752 CJO=4p M=.4 TT=20n mfg=OnSemi)\n").unwrap();
        let job = Job { id: "d".into(), mpn: "D1N4148".into(), kind: "diode".into(), ty: "model:D".into(), path: f, line: 2, pins: vec![], raw_failed: None, relax: 0, skip: vec![] };
        let mut w = Worker::new(vec![]);
        let o = w.validate(&job);
        assert_eq!(o.status, "works", "{o:?}");
        assert_eq!(o.mapped.as_ref().unwrap().class, "exact");
        let e = o.engine.unwrap();
        assert!(e.pass, "{e:?}");
        assert!((o.m["vf_10m"] - 0.7).abs() < 0.1, "{:?}", o.m);
    }

    /// A vendor JFET card with series RD / RS, the Sydney B parameter, a gate diode with N, depletion capacitances and
    /// the temperature terms: the live engine must reproduce ngspice's bench curves to the verification tolerance.
    /// Before the mapper passed these on (only VTO, BETA, LAMBDA, IS went through), 1,207 of 1,331 catalog JFETs
    /// missed the 1e-6 test by the dropped RD / RS alone.
    #[test]
    fn jfet_cards_with_full_parameters_match_ngspice() {
        bs_ngspice::require_ngspice!();
        let dir = std::env::temp_dir().join(format!("bs-models-j-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("j.lib");
        std::fs::write(
            &f,
            "* j
.MODEL KP103E PJF VTO=-0.8 BETA=0.0008 LAMBDA=0.02 RD=40 RS=7 IS=1.2195e-11 CGD=26.5P CGS=12P PB=1 B=1 KF=1e-18 AF=0.7 FC=0.5 MFG=USSR
             .MODEL J2N3821 NJF(Beta=1.517m Betatce=-500m Rd=1 Rs=1 Lambda=2.045m Vto=-846.7m Vtotc=-2.5m Is=181.3f Isr=1.747p N=1 Nr=2 Xti=3 Alpha=2.543u Vk=152.2 Cgd=4p M=311.4m Pb=500m Fc=500m Cgs=4.627p Kf=1.43e-002f Af=1)
             .MODEL JB NJF(VTO=-3.1 BETA=2.2m LAMBDA=0.03 RD=12 RS=9 N=1.3 B=0.6 IS=2e-13 PB=0.7 FC=0.4 CGS=5p CGD=2p TCV=2m BEX=-1.2 XTI=2.5 EG=1.05 TNOM=30)
",
        )
        .unwrap();
        for (i, (mpn, ty)) in [("KP103E", "pjf"), ("J2N3821", "njf"), ("JB", "njf")].into_iter().enumerate() {
            let job = Job { id: format!("j{i}"), mpn: mpn.into(), kind: "jfet".into(), ty: if ty == "pjf" { "model:PJF" } else { "model:NJF" }.into(), path: f.clone(), line: [2, 3, 4][i], pins: vec![], raw_failed: None, relax: 0, skip: vec![] };
            let mut w = Worker::new(vec![]);
            let o = w.validate(&job);
            assert_eq!(o.status, "works", "{mpn}: {o:?}");
            let mp = o.mapped.as_ref().unwrap();
            assert_eq!((mp.ty.as_str(), mp.class.as_str()), (ty, "exact"), "{mpn}: {mp:?}");
            for k in ["rd", "rs", "cgs", "cgd", "pb", "fc"] {
                assert!(mp.params.contains_key(k), "{mpn}: {k} not mapped: {mp:?}");
            }
            let e = o.engine.unwrap();
            eprintln!("{mpn}: engine vs ngspice worst {:.3e} of the tolerance, at {}", e.worst, e.at);
            assert!(e.pass, "{mpn}: engine differs from ngspice: {e:?}");
        }
    }

    /// RKM numbers in a JFET card (J2SK389BL: `Lambda=1m2 Is=6f32 Cgs=71p2`): ngspice reads the text as written with 1m / 6f /
    /// 71p, the live view with LTspice's 1.2m / 6.32f / 71.2p. The converter now writes the numbers out (a required rule), and
    /// validation takes the converted text as the model, so engine and ngspice agree.
    #[test]
    fn rkm_jfet_card_matches_ngspice() {
        bs_ngspice::require_ngspice!();
        let dir = std::env::temp_dir().join(format!("bs-models-jrkm-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("j.lib");
        std::fs::write(&f, "* j
.model J2SK389BL NJF (Vto=-2.5 Beta=6m Lambda=1m2 Rd=4.95 Rs=4.45 Is=6f32 Pb=1 Fc=.5 Cgs=71p2 Cgd=18p9)
").unwrap();
        let job = Job { id: "jr".into(), mpn: "J2SK389BL".into(), kind: "jfet".into(), ty: "model:NJF".into(), path: f.clone(), line: 2, pins: vec![], raw_failed: None, relax: 0, skip: vec![] };
        let mut w = Worker::new(vec![]);
        let o = w.validate(&job);
        assert_eq!(o.status, "converted", "{o:?}");
        let mp = o.mapped.as_ref().unwrap();
        assert!((mp.params["lambda"] - 1.2e-3).abs() < 1e-12 && (mp.params["cgs"] - 71.2e-12).abs() < 1e-18, "{mp:?}");
        let e = o.engine.unwrap();
        eprintln!("J2SK389BL: engine vs ngspice worst {:.3e} of the tolerance, at {}", e.worst, e.at);
        assert!(e.pass, "engine differs from ngspice: {e:?}");
    }

    #[test]
    fn settled_pins_from_the_catalog_entry() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // role letters replace the numbered header pins
        assert_eq!(settled_pins(&v(&["B", "C", "E"]), &v(&["7", "8", "9"])), Some(v(&["B", "C", "E"])));
        // a four-pin subcircuit: roles among other names
        assert_eq!(settled_pins(&v(&["E", "C", "B", "12"]), &v(&["1", "2", "3", "4"])), Some(v(&["E", "C", "B", "12"])));
        // a MOSFET with thermal pins
        assert_eq!(settled_pins(&v(&["D", "G", "S", "Tj", "Tcase"]), &v(&["1", "2", "3", "4", "5"])), Some(v(&["D", "G", "S", "Tj", "Tcase"])));
        // the header's own pins, other counts, or no roles: nothing to settle
        assert_eq!(settled_pins(&v(&["C", "B", "E"]), &v(&["C", "B", "E"])), None);
        assert_eq!(settled_pins(&v(&["B", "C"]), &v(&["1", "2", "3"])), None);
        assert_eq!(settled_pins(&v(&["IN", "OUT", "GND"]), &v(&["1", "2", "3"])), None);
        // the order reaches the bench: B C E means the first header pin is the base
        let (cl, perm) = discrete_subckt_class("npn", &v(&["B", "C", "E"])).unwrap();
        assert!(matches!(cl, Class::Bjt { pnp: false }));
        assert_eq!(perm, vec![Some(1), Some(0), Some(2)]);
    }

    #[test]
    fn thermal_pins_are_held_at_25_degrees_and_tj_is_left_to_the_model() {
        for p in ["Tcase", "Tc", "Ta", "T_case", "Tamb"] {
            assert!(is_thermal_boundary_pin(p), "{p}");
        }
        assert!(!is_thermal_boundary_pin("Tj"));
        let pins: Vec<String> = ["1", "2", "3", "Tj", "Tcase"].iter().map(|s| s.to_string()).collect();
        let (cl, perm) = discrete_subckt_class("nmos", &pins).unwrap();
        let benches = crate::bench::discrete_subckt(cl);
        let b = remap_bench(&benches[0], &perm, &pins);
        let lines = b.spice_lines('X', "STF");
        assert!(lines.iter().any(|l| l.starts_with("VTCASE bstc 0") && l.contains("25")), "{lines:?}");
        assert!(lines.iter().any(|l| l.starts_with("RX3 bsx3 0")), "{lines:?}");
        let x = lines.iter().find(|l| l.starts_with('X')).unwrap();
        assert!(x.contains("bstc") && x.contains("bsx3"), "{x}");
    }

    #[test]
    fn junction_pin_can_be_held_at_the_case_temperature() {
        assert!(is_thermal_junction_pin("Tj") && is_thermal_junction_pin("T_j") && !is_thermal_junction_pin("Tcase"));
        let pins: Vec<String> = ["1", "2", "3", "Tj", "Tcase"].iter().map(|s| s.to_string()).collect();
        let (cl, perm) = discrete_subckt_class("nmos", &pins).unwrap();
        let benches = crate::bench::discrete_subckt(cl);
        let free = remap_bench(&benches[0], &perm, &pins).spice_lines('X', "STF");
        let held = remap_bench_held(&benches[0], &perm, &pins, true).spice_lines('X', "STF");
        assert!(free.iter().any(|l| l.starts_with("RX3 bsx3 0")), "{free:?}");
        assert!(!held.iter().any(|l| l.starts_with("RX3")), "{held:?}");
        let x = held.iter().find(|l| l.starts_with('X')).unwrap();
        assert!(x.ends_with("bstc bstc STF") || x.contains("bstc bstc"), "{x}");
    }
}
