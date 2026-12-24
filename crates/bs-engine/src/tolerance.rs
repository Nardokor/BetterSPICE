//! Tolerance analysis: Monte Carlo and worst case on the part tolerances of a circuit.
//!
//! A part carries `p.tol` (percent, a number or "5%") and `p.tolDist` (`gauss`, the default, or `uniform`). A resistor
//! with no `tol` counts as 1 %, a capacitor 10 %, an inductor 20 % in this analysis only: every other part is exact
//! unless it sets one, and a part with `tol` 0 is exact. Nothing changes in an ordinary run: a part with no `tol`
//! keeps its exact value everywhere else.
//!
//! * `gauss`: the tolerance is the 3-sigma limit, so sigma = tol / 3, and the draw is cut at +-3 sigma (a part outside its
//!   tolerance was sorted out). `uniform`: flat between -tol and +tol.
//! * Monte Carlo: `n` runs, each part drawn independently. The same seed gives the same plan on every run.
//! * Worst case: every toleranced part at its low or high end. Up to `WC_FULL_MAX` parts all `2^n` corners run (the
//!   extremes of a monotonic response are among them exactly). More parts run one-at-a-time first (`2n` runs), then
//!   corners ordered by how much each part moves the chosen measurement: the top 1, top 2 ... parts all pushing the
//!   measurement up, and the same pushing it down (`2n` runs). That finds the extremes of a monotonic response with `4n`
//!   runs instead of `2^n`.
//!
//! `plan_*` are pure and shared by the native runner (`run`) and the browser (WASM `tolPlan`), so a seed means the same runs
//! in the app and in the CLI.

use crate::math::CrMath as _;
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::analysis::{self, SimOptions};
use crate::circuit::{Circuit, Part};
use crate::diag::{codes, Diag};
use crate::measure::{self, Data, MeasureDef, MeasureResult};
use crate::threads;
use crate::types::{AcResult, OpResult, Waves};

/// Most analyses run at once (memory: five agents or a user's other work share the machine).
pub const MAX_JOBS: usize = 6;
/// Up to this many toleranced parts every worst-case corner runs (2^8 = 256).
pub const WC_FULL_MAX: usize = 8;
/// Most Monte Carlo runs one call accepts.
pub const MAX_RUNS: usize = 20_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Dist {
    #[default]
    Gauss,
    Uniform,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Mc,
    Worst,
}

/// One toleranced part value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TolPart {
    pub id: String,
    /// The parameter the tolerance applies to (`r`, `c`, `l`, `v`, `i`).
    pub key: String,
    pub nominal: f64,
    /// Tolerance as a fraction (0.01 = 1 %).
    pub tol: f64,
    pub dist: Dist,
    /// The part sets its tolerance itself (false: the default of its kind).
    pub explicit: bool,
    /// `tol` is an absolute amount in the unit of `key` (op-amp offset in volts, crystal offset in ppm), not a fraction:
    /// the value is `nominal + tol * d` instead of `nominal * (1 + tol * d)`.
    #[serde(default)]
    pub abs: bool,
    /// A kind added after the first release of this analysis (`EXTRA_TOLS`): it draws from its own random stream, so the
    /// draws of the older kinds in the same circuit do not move.
    #[serde(default)]
    pub fresh: bool,
}

impl TolPart {
    /// The value at `d` (a draw in [-1, 1] as a fraction of the tolerance).
    pub fn at(&self, d: f64) -> f64 {
        if self.abs {
            self.nominal + self.tol * d
        } else {
            self.nominal * (1.0 + self.tol * d)
        }
    }
}

/// One toleranced key of a part kind added after the first release.
pub struct ExtraTol {
    pub kinds: &'static [&'static str],
    /// The key that varies.
    pub key: &'static str,
    /// The key that holds the tolerance.
    pub tol_key: &'static str,
    /// Absolute (the tolerance is in the unit of `key`) or relative (percent).
    pub abs: bool,
    /// The value of `key` when the part does not set it (None: the part must set it).
    pub default: Option<f64>,
    /// Multiplier from the tolerance key's unit to the unit of `key` (relative: 0.01 for percent).
    pub scale: f64,
    /// What the key is, for the documentation and the UI.
    pub what: &'static str,
}

/// Part kinds beyond `tol_key` that the Tolerance analysis varies, each with its distribution (`tolDist`, default gauss with
/// the tolerance as the 3-sigma limit) and the key it moves. A part is toleranced here only when it sets the tolerance key
/// itself (above zero), unlike resistors, capacitors and inductors, which have a default. docs/DEVICES.md lists them.
pub const EXTRA_TOLS: &[ExtraTol] = &[
    ExtraTol { kinds: &["reg"], key: "vset", tol_key: "tol", abs: false, default: None, scale: 0.01, what: "regulator output accuracy (%)" },
    ExtraTol { kinds: &["buckic"], key: "vref", tol_key: "tol", abs: false, default: Some(0.8), scale: 0.01, what: "feedback reference accuracy (%)" },
    ExtraTol { kinds: &["boostic"], key: "vref", tol_key: "tol", abs: false, default: Some(0.6), scale: 0.01, what: "feedback reference accuracy (%)" },
    ExtraTol { kinds: &["opamp", "comparator", "inamp", "csa"], key: "vos", tol_key: "vos_max", abs: true, default: Some(0.0), scale: 1.0, what: "input offset limit (V)" },
    ExtraTol { kinds: &["led", "diode"], key: "vf_dev", tol_key: "vf_tol", abs: true, default: Some(0.0), scale: 1.0, what: "forward-voltage spread (V)" },
    ExtraTol { kinds: &["diode"], key: "bv", tol_key: "bv_tol", abs: false, default: None, scale: 0.01, what: "zener / breakdown voltage (%)" },
    ExtraTol { kinds: &["xtal", "osc"], key: "ppm", tol_key: "ppm_tol", abs: true, default: Some(0.0), scale: 1.0, what: "frequency tolerance (ppm)" },
    ExtraTol { kinds: &["resonator"], key: "freq", tol_key: "tol", abs: false, default: None, scale: 0.01, what: "frequency tolerance (%)" },
    ExtraTol { kinds: &["xfmr", "xfmr_multi"], key: "ratio", tol_key: "ratio_tol", abs: false, default: None, scale: 0.01, what: "turns ratio (%)" },
    ExtraTol { kinds: &["timer555", "timer556"], key: "kthr", tol_key: "kthr_tol", abs: false, default: Some(1.0), scale: 0.01, what: "threshold level (%)" },
    ExtraTol { kinds: &["timer555", "timer556"], key: "ktrig", tol_key: "ktrig_tol", abs: false, default: Some(0.5), scale: 0.01, what: "trigger level (%)" },
    ExtraTol { kinds: &["ntc", "ptc"], key: "r25", tol_key: "tol", abs: false, default: None, scale: 0.01, what: "resistance at 25 C (%)" },
    ExtraTol { kinds: &["ntc"], key: "beta", tol_key: "beta_tol", abs: false, default: None, scale: 0.01, what: "B value (%)" },
    ExtraTol { kinds: &["rtd"], key: "r0", tol_key: "tol", abs: false, default: None, scale: 0.01, what: "resistance at 0 C (%)" },
    ExtraTol { kinds: &["asensor"], key: "sens", tol_key: "sens_tol", abs: false, default: None, scale: 0.01, what: "sensitivity (%)" },
    ExtraTol { kinds: &["asensor"], key: "offset", tol_key: "offset_tol", abs: true, default: Some(0.0), scale: 1.0, what: "offset (output units)" },
    ExtraTol { kinds: &["hall"], key: "sens", tol_key: "sens_tol", abs: false, default: Some(14.0), scale: 0.01, what: "sensitivity (%)" },
    ExtraTol { kinds: &["solar"], key: "isc", tol_key: "tol", abs: false, default: None, scale: 0.01, what: "short-circuit current (%)" },
    ExtraTol { kinds: &["adc", "dac"], key: "ofs_lsb", tol_key: "ofs_max", abs: true, default: Some(0.0), scale: 1.0, what: "offset error limit (LSB)" },
    ExtraTol { kinds: &["adc", "dac"], key: "gain_err", tol_key: "gain_max", abs: true, default: Some(0.0), scale: 1.0, what: "gain error limit (%)" },
];

/// The parameter a tolerance applies to, by part kind.
pub fn tol_key(kind: &str) -> Option<&'static str> {
    match kind {
        "res" => Some("r"),
        "cap" => Some("c"),
        "ind" => Some("l"),
        "vdc" | "battery" | "vref" => Some("v"),
        "ldo" => Some("vset"),
        "idc" => Some("i"),
        _ => None,
    }
}

/// Tolerance in percent a part of this kind has when it sets none.
pub fn default_tol_pct(kind: &str) -> Option<f64> {
    match kind {
        "res" => Some(1.0),
        "cap" => Some(10.0),
        "ind" => Some(20.0),
        _ => None,
    }
}

/// `p.tol` in percent: a number, or text such as "5" or "5 %".
fn parse_pct(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().trim_end_matches('%').trim().parse::<f64>().ok(),
        _ => None,
    }
    .filter(|x| x.is_finite() && *x >= 0.0)
}

fn parse_dist(p: &Part) -> Dist {
    match p.str("tolDist").map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("uniform") | Some("flat") | Some("rect") => Dist::Uniform,
        _ => Dist::Gauss,
    }
}

/// The toleranced values of a circuit, in part order: parts of a kind with a tolerance key whose effective tolerance is
/// above zero and whose value is a non-zero number.
pub fn tol_parts(c: &Circuit) -> Vec<TolPart> {
    let mut out = Vec::new();
    for p in &c.parts {
        let Some(key) = tol_key(&p.kind) else { continue };
        if !p.has(key) {
            continue;
        }
        let nominal = p.num(key, f64::NAN);
        if !nominal.is_finite() || nominal == 0.0 {
            continue;
        }
        let set = p.p.get("tol").and_then(parse_pct);
        let (pct, explicit) = match (set, p.has("tol")) {
            (Some(x), _) => (x, true),
            (None, true) => (0.0, true), // unreadable text: treated as no tolerance
            (None, false) => (default_tol_pct(&p.kind).unwrap_or(0.0), false),
        };
        if pct > 0.0 {
            out.push(TolPart { id: p.id.clone(), key: key.into(), nominal, tol: pct / 100.0, dist: parse_dist(p), explicit, abs: false, fresh: false });
        }
    }
    // the kinds added later: after the older ones, so that the order of the older parts (and their draws) stays
    for p in &c.parts {
        for e in EXTRA_TOLS.iter().filter(|e| e.kinds.contains(&p.kind.as_str())) {
            let Some(t) = p.p.get(e.tol_key).and_then(parse_pct).filter(|t| *t > 0.0) else { continue };
            let nominal = if p.has(e.key) { p.num(e.key, f64::NAN) } else { e.default.unwrap_or(f64::NAN) };
            if !nominal.is_finite() || (!e.abs && nominal == 0.0) {
                continue;
            }
            out.push(TolPart { id: p.id.clone(), key: e.key.into(), nominal, tol: t * e.scale, dist: parse_dist(p), explicit: true, abs: e.abs, fresh: true });
        }
    }
    out
}

// ------------------------------------------------------------------------------------------------ random numbers

/// SplitMix64: small, fast, passes BigCrush, identical on every platform.
#[derive(Clone, Debug)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        let mut r = Rng(seed ^ 0x9E37_79B9_7F4A_7C15);
        r.next_u64();
        r
    }
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    /// Uniform in (0, 1).
    pub fn unit(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }
    /// Standard normal (Box-Muller).
    pub fn normal(&mut self) -> f64 {
        let (a, b) = (self.unit(), self.unit());
        (-2.0 * a.cr_ln()).sqrt() * (2.0 * std::f64::consts::PI * b).cr_cos()
    }
    /// A draw in [-1, 1] as a fraction of the tolerance.
    pub fn delta(&mut self, d: Dist) -> f64 {
        match d {
            Dist::Uniform => 2.0 * self.unit() - 1.0,
            Dist::Gauss => loop {
                let z = self.normal();
                if z.abs() <= 3.0 {
                    return z / 3.0;
                }
            },
        }
    }
}

/// Standard deviation of one draw as a fraction of the tolerance: the closed forms the tests check against.
pub fn sigma_of(d: Dist) -> f64 {
    match d {
        Dist::Uniform => 1.0 / 3f64.sqrt(),
        // normal cut at +-3 sigma: variance 1 - 6 phi(3) / (2 Phi(3) - 1)
        Dist::Gauss => {
            let phi3 = (-4.5f64).cr_exp() / (2.0 * std::f64::consts::PI).sqrt();
            let mass = 0.997_300_203_936_739_8; // 2 Phi(3) - 1
            ((1.0 - 6.0 * phi3 / mass).sqrt()) / 3.0
        }
    }
}

// ------------------------------------------------------------------------------------------------ plans

/// `n` Monte Carlo runs: the value of every part in each.
///
/// The older kinds draw from the stream of `seed` (one draw per part and run, in part order: the same numbers as before
/// the later kinds existed), the later ones (`fresh`) from a second stream of their own, so adding a part of a later
/// kind never moves the value of any other part.
pub fn plan_mc(parts: &[TolPart], n: usize, seed: u64) -> Vec<Vec<f64>> {
    let mut rng = Rng::new(seed);
    let mut rng2 = Rng::new(seed ^ 0xA5A5_5A5A_C3C3_3C3C);
    (0..n).map(|_| parts.iter().map(|p| p.at(if p.fresh { rng2.delta(p.dist) } else { rng.delta(p.dist) })).collect()).collect()
}

fn lo(p: &TolPart) -> f64 {
    p.at(-1.0)
}
fn hi(p: &TolPart) -> f64 {
    p.at(1.0)
}

/// Every corner (each part low or high), `2^n` runs. Part 0 is the fastest-changing bit.
pub fn plan_corners(parts: &[TolPart]) -> Vec<Vec<f64>> {
    (0..1usize << parts.len()).map(|k| parts.iter().enumerate().map(|(i, p)| if k >> i & 1 == 1 { hi(p) } else { lo(p) }).collect()).collect()
}

/// One part at a time: for part i the run `2i` has it low and the run `2i + 1` high, the others nominal.
pub fn plan_oat(parts: &[TolPart]) -> Vec<Vec<f64>> {
    let mut out = Vec::with_capacity(parts.len() * 2);
    for i in 0..parts.len() {
        for high in [false, true] {
            out.push(parts.iter().enumerate().map(|(j, p)| if j != i { p.nominal } else if high { hi(p) } else { lo(p) }).collect());
        }
    }
    out
}

/// Sensitivity-ordered corners. `effect[i]` is the measurement at part i high minus at part i low (from the `plan_oat`
/// runs). The parts are ordered by |effect|; run `2k` has the top k+1 parts at the end that raises the measurement and
/// the rest nominal, run `2k + 1` the same with the opposite ends (so the last two runs are the full extremes).
pub fn plan_nested(parts: &[TolPart], effect: &[f64]) -> Vec<Vec<f64>> {
    let mut order: Vec<usize> = (0..parts.len()).collect();
    order.sort_by(|a, b| effect[*b].abs().partial_cmp(&effect[*a].abs()).unwrap_or(std::cmp::Ordering::Equal).then(a.cmp(b)));
    let mut out = Vec::with_capacity(parts.len() * 2);
    for k in 0..parts.len() {
        for up in [true, false] {
            let mut v: Vec<f64> = parts.iter().map(|p| p.nominal).collect();
            for &i in &order[..=k] {
                let high = (effect[i] >= 0.0) == up;
                v[i] = if high { hi(&parts[i]) } else { lo(&parts[i]) };
            }
            out.push(v);
        }
    }
    out
}

// ------------------------------------------------------------------------------------------------ applying a run

/// A copy of the circuit with the part values of one run.
pub fn apply(c: &Circuit, parts: &[TolPart], values: &[f64]) -> Circuit {
    let mut out = c.clone();
    // the values change below: the load-time check verdict no longer covers this copy, so an analysis checks it as before
    out.checked = false;
    for (tp, v) in parts.iter().zip(values) {
        if let Some(p) = out.parts.iter_mut().find(|p| p.id == tp.id) {
            p.p.insert(tp.key.clone(), serde_json::json!(*v));
        }
    }
    out
}

// ------------------------------------------------------------------------------------------------ running

/// The analysis each run repeats.
#[derive(Clone, Debug, PartialEq)]
pub enum Base {
    Op,
    Tran { stop: f64, max_step: f64 },
    Ac { source: String, f_start: f64, f_stop: f64, ppd: u32 },
    Dc { source: String, start: f64, stop: f64, step: f64 },
}

#[derive(Clone, Debug)]
pub enum Out {
    Waves(Waves),
    Ac(AcResult),
    Op(OpResult),
}

impl Out {
    pub fn data(&self) -> Data<'_> {
        match self {
            Out::Waves(w) => Data::Waves(w),
            Out::Ac(a) => Data::Ac(a),
            Out::Op(o) => Data::Op(o),
        }
    }
}

/// The subcircuits this engine would leave out of a run, their pins open: a vendor part with no live model (only Simulate runs it, in
/// ngspice), or a box with no model at all (Simulate refuses it too). Their ids and a text that names them, `X1 (LM358)`. A probe, a label
/// or a part bypassed on purpose is not one of them.
pub fn left_out(c: &Circuit) -> Option<(Vec<String>, String)> {
    let out: Vec<&Part> = c.parts.iter().filter(|p| p.kind == "subckt" && crate::devices::subckt::equiv_units(p).is_none()).collect();
    if out.is_empty() {
        return None;
    }
    let name = |p: &Part| match ["model", "modelId"].iter().find_map(|k| p.str(k).filter(|s| !s.trim().is_empty())) {
        Some(m) => format!("{} ({m})", p.id),
        None => p.id.clone(),
    };
    Some((out.iter().map(|p| p.id.clone()).collect(), out.iter().map(|p| name(p)).collect::<Vec<_>>().join(", ")))
}

/// Why a tolerance run does not start: a part it would leave out ([`left_out`]).
pub fn check_live(c: &Circuit) -> Result<(), Vec<Diag>> {
    match left_out(c) {
        None => Ok(()),
        Some((ids, names)) => Err(vec![Diag::error(codes::E_MODEL, format!("Tolerance cannot run {names}: no live model."), "Assign a model that runs live, or take the part out.").with_parts(ids)]),
    }
}

/// One run of `base` on this engine. It refuses a circuit with a part it would leave out, so no caller compares wrong runs.
pub fn run_base(c: &Circuit, base: &Base) -> Result<Out, Vec<Diag>> {
    if let Some((ids, names)) = left_out(c) {
        return Err(vec![Diag::error(codes::E_MODEL, format!("The built-in engine cannot run {names}: no live model."), "Assign a model that runs live, or take the part out.").with_parts(ids)]);
    }
    let o = SimOptions::for_circuit(c);
    Ok(match base {
        Base::Op => Out::Op(analysis::op_with(c, &o)?),
        Base::Tran { stop, max_step } => Out::Waves(analysis::tran_with(c, *stop, *max_step, &o)?),
        Base::Ac { source, f_start, f_stop, ppd } => Out::Ac(analysis::ac_with(c, source, *f_start, *f_stop, *ppd, &o)?),
        Base::Dc { source, start, stop, step } => Out::Waves(analysis::dc_sweep_with(c, source, *start, *stop, *step, &o)?),
    })
}

#[derive(Clone, Debug)]
pub struct Spec {
    pub base: Base,
    pub mode: Mode,
    pub n: usize,
    pub seed: u64,
    /// Worst case with more than `WC_FULL_MAX` parts orders its corners by this measurement (index into the list).
    pub metric: usize,
    /// Keep the full result of every run (the UI overlay); false keeps only the measurements (the CLI).
    pub keep: bool,
}

impl Default for Spec {
    fn default() -> Spec {
        Spec { base: Base::Op, mode: Mode::Mc, n: 200, seed: 1, metric: 0, keep: false }
    }
}

#[derive(Clone, Debug)]
pub struct RunResult {
    /// Part values of this run, in `Report::parts` order.
    pub values: Vec<f64>,
    pub measures: Vec<MeasureResult>,
    pub out: Option<Out>,
    /// The engine's error when the run failed (no convergence ...).
    pub error: Option<String>,
}

/// Statistics of one measurement over the runs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MeasureStats {
    pub name: String,
    pub unit: String,
    pub nominal: Option<f64>,
    /// Runs that gave a value.
    pub count: usize,
    pub mean: f64,
    pub sigma: f64,
    pub min: f64,
    pub max: f64,
    pub min_run: Option<usize>,
    pub max_run: Option<usize>,
    pub limit_min: Option<f64>,
    pub limit_max: Option<f64>,
    /// Runs that pass the limits (failed runs and runs without a value count as fails); `None` without limits.
    pub pass: Option<usize>,
    /// Percent of all runs that pass.
    pub yield_pct: Option<f64>,
}

/// How much each part moves one measurement.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Sens {
    pub id: String,
    pub key: String,
    /// Monte Carlo: correlation of the part value with the measurement (-1..1).
    pub corr: Option<f64>,
    /// Worst case: the measurement at the part's high end minus at its low end, the others nominal.
    pub effect: Option<f64>,
    /// Share of the total (percent): squared correlation (Monte Carlo) or |effect| (worst case).
    pub share: f64,
}

#[derive(Clone, Debug)]
pub struct Report {
    pub parts: Vec<TolPart>,
    pub mode: Mode,
    pub nominal: RunResult,
    pub runs: Vec<RunResult>,
    pub stats: Vec<MeasureStats>,
    /// `sens[m]` is the sensitivity of measurement m, one entry per part.
    pub sens: Vec<Vec<Sens>>,
    /// Runs where every limit passed, percent of all runs; `None` when no measurement has a limit.
    pub yield_pct: Option<f64>,
    pub failed_runs: usize,
}

fn one(c: &Circuit, spec: &Spec, defs: &[MeasureDef], parts: &[TolPart], values: Vec<f64>) -> RunResult {
    let r = one_run(c, spec, defs, parts, values);
    // one more run of the plan is done (`plan`), counted for the owner that asks how far the analysis is
    analysis::run_state::step(analysis::run_state::owner_on_this_thread());
    r
}

fn one_run(c: &Circuit, spec: &Spec, defs: &[MeasureDef], parts: &[TolPart], values: Vec<f64>) -> RunResult {
    let cc = apply(c, parts, &values);
    match run_base(&cc, &spec.base) {
        Ok(out) => {
            let measures = measure::eval_all(defs, &out.data());
            RunResult { values, measures, out: spec.keep.then_some(out), error: None }
        }
        Err(d) => {
            let msg = d.iter().find(|x| x.severity == crate::diag::Severity::Error).or(d.first()).map(|x| format!("{} {}", x.message, x.fix).trim().to_string()).unwrap_or_else(|| "The run failed.".into());
            let measures = defs
                .iter()
                .map(|m| MeasureResult { name: m.name.clone(), kind: m.kind.clone(), value: None, unit: String::new(), pass: measure::verdict(None, m.min, m.max), min: m.min, max: m.max, note: Some(msg.clone()) , phase: None })
                .collect();
            RunResult { values, measures, out: None, error: Some(msg) }
        }
    }
}

/// Run `plan` (part values per run) at most `MAX_JOBS` at a time; the results keep the plan's order. The pool runs under
/// the caller's [`analysis::run_state`] owner, so a task that began this analysis can stop every run it spread out
/// (`cancel_of`) and not only the one on its own thread; a caller with no owner (the CLI, the app without a run id) gets
/// owner 0, which is `threads::map_n`.
fn run_many(c: &Circuit, spec: &Spec, defs: &[MeasureDef], parts: &[TolPart], plan: Vec<Vec<f64>>) -> Vec<RunResult> {
    let t = threads::for_jobs(plan.len()).min(MAX_JOBS);
    let owner = analysis::run_state::owner_on_this_thread();
    analysis::run_state::plan(owner, plan.len());
    threads::map_n_owned(owner, &plan, t, |v| one(c, spec, defs, parts, v.clone()))
}

/// The tolerance analysis. Errors only for a bad request (no runs); a run that fails is a result (`error`).
pub fn run(c: &Circuit, spec: &Spec, defs: &[MeasureDef]) -> Result<Report, Vec<Diag>> {
    check_live(c)?;
    if spec.mode == Mode::Mc && (spec.n == 0 || spec.n > MAX_RUNS) {
        return Err(vec![Diag::error(crate::diag::codes::E_PARAM, format!("The number of runs must be between 1 and {MAX_RUNS}, got {}.", spec.n), "Use for example 200 runs.")]);
    }
    let parts = tol_parts(c);
    // a Monte Carlo is the nominal run and `n` more: say so first, so the share of the runs done starts at 0 and only goes up
    if spec.mode == Mode::Mc {
        analysis::run_state::plan(analysis::run_state::owner_on_this_thread(), spec.n + 1);
    }
    let nominal = one(c, spec, defs, &parts, parts.iter().map(|p| p.nominal).collect());
    if let Some(e) = &nominal.error {
        return Err(vec![Diag::error(crate::diag::codes::E_PARAM, format!("The nominal run failed, so there is nothing to compare: {e}"), "Fix the circuit first (run the analysis once without tolerance).")]);
    }
    let runs: Vec<RunResult> = match spec.mode {
        Mode::Mc => run_many(c, spec, defs, &parts, plan_mc(&parts, spec.n, spec.seed)),
        Mode::Worst if parts.len() <= WC_FULL_MAX => run_many(c, spec, defs, &parts, plan_corners(&parts)),
        Mode::Worst => {
            if defs.is_empty() {
                return Err(vec![Diag::error(crate::diag::codes::E_PARAM, format!("Worst case with {} toleranced parts needs a measurement to order the corners by.", parts.len()), "Add a measurement (for example the final value of the output).")]);
            }
            let m = spec.metric.min(defs.len() - 1);
            let mut runs = run_many(c, spec, defs, &parts, plan_oat(&parts));
            let effect: Vec<f64> = (0..parts.len())
                .map(|i| match (runs[2 * i + 1].measures[m].value, runs[2 * i].measures[m].value) {
                    (Some(h), Some(l)) => h - l,
                    _ => 0.0,
                })
                .collect();
            runs.extend(run_many(c, spec, defs, &parts, plan_nested(&parts, &effect)));
            runs
        }
    };
    Ok(summarize(parts, spec.mode, nominal, runs, defs))
}

/// Statistics, yield and sensitivities of finished runs.
pub fn summarize(parts: Vec<TolPart>, mode: Mode, nominal: RunResult, runs: Vec<RunResult>, defs: &[MeasureDef]) -> Report {
    let mut stats = Vec::new();
    let mut sens = Vec::new();
    let oat = mode == Mode::Worst && parts.len() > WC_FULL_MAX;
    for (mi, d) in defs.iter().enumerate() {
        let vals: Vec<(usize, f64)> = runs.iter().enumerate().filter_map(|(k, r)| r.measures.get(mi).and_then(|m| m.value).map(|v| (k, v))).collect();
        let n = vals.len();
        let mean = if n > 0 { vals.iter().map(|x| x.1).sum::<f64>() / n as f64 } else { f64::NAN };
        let sigma = if n > 1 { (vals.iter().map(|x| (x.1 - mean).cr_powi(2)).sum::<f64>() / (n - 1) as f64).sqrt() } else { 0.0 };
        let (mut mn, mut mx) = (None::<(usize, f64)>, None::<(usize, f64)>);
        for &(k, v) in &vals {
            if mn.is_none_or(|b| v < b.1) {
                mn = Some((k, v));
            }
            if mx.is_none_or(|b| v > b.1) {
                mx = Some((k, v));
            }
        }
        let limited = d.min.is_some() || d.max.is_some();
        let pass = limited.then(|| runs.iter().filter(|r| r.measures.get(mi).and_then(|m| m.pass) == Some(true)).count());
        stats.push(MeasureStats {
            name: d.name.clone(),
            unit: nominal.measures.get(mi).map(|m| m.unit.clone()).unwrap_or_default(),
            nominal: nominal.measures.get(mi).and_then(|m| m.value),
            count: n,
            mean,
            sigma,
            min: mn.map(|x| x.1).unwrap_or(f64::NAN),
            max: mx.map(|x| x.1).unwrap_or(f64::NAN),
            min_run: mn.map(|x| x.0),
            max_run: mx.map(|x| x.0),
            limit_min: d.min,
            limit_max: d.max,
            pass,
            yield_pct: pass.map(|p| 100.0 * p as f64 / runs.len().max(1) as f64),
        });
        sens.push(sensitivity(&parts, mode, oat, &runs, mi));
    }
    let any_limit = defs.iter().any(|d| d.min.is_some() || d.max.is_some());
    let yield_pct = any_limit.then(|| {
        let ok = runs.iter().filter(|r| r.error.is_none() && r.measures.iter().all(|m| m.pass != Some(false))).count();
        100.0 * ok as f64 / runs.len().max(1) as f64
    });
    let failed_runs = runs.iter().filter(|r| r.error.is_some()).count();
    Report { parts, mode, nominal, runs, stats, sens, yield_pct, failed_runs }
}

fn sensitivity(parts: &[TolPart], mode: Mode, oat: bool, runs: &[RunResult], mi: usize) -> Vec<Sens> {
    let val = |k: usize| runs.get(k).and_then(|r| r.measures.get(mi)).and_then(|m| m.value);
    let mut out: Vec<Sens> = Vec::new();
    match mode {
        Mode::Mc => {
            let rows: Vec<(usize, f64)> = runs.iter().enumerate().filter_map(|(k, _)| val(k).map(|v| (k, v))).collect();
            let n = rows.len() as f64;
            let my = rows.iter().map(|r| r.1).sum::<f64>() / n.max(1.0);
            for (i, p) in parts.iter().enumerate() {
                let xs: Vec<f64> = rows.iter().map(|r| runs[r.0].values[i]).collect();
                let mx = xs.iter().sum::<f64>() / n.max(1.0);
                let (mut sxy, mut sxx, mut syy) = (0.0, 0.0, 0.0);
                for (x, r) in xs.iter().zip(&rows) {
                    sxy += (x - mx) * (r.1 - my);
                    sxx += (x - mx).cr_powi(2);
                    syy += (r.1 - my).cr_powi(2);
                }
                let corr = if sxx > 0.0 && syy > 0.0 { Some(sxy / (sxx * syy).sqrt()) } else { None };
                out.push(Sens { id: p.id.clone(), key: p.key.clone(), corr, effect: None, share: 0.0 });
            }
            let tot: f64 = out.iter().map(|s| s.corr.unwrap_or(0.0).cr_powi(2)).sum();
            for s in &mut out {
                s.share = if tot > 0.0 { 100.0 * s.corr.unwrap_or(0.0).cr_powi(2) / tot } else { 0.0 };
            }
        }
        Mode::Worst => {
            // the one-at-a-time effect: from the OAT runs, or from the corners (the mean over the corners with the part
            // high minus the mean with it low, a main effect of the factorial design)
            for (i, p) in parts.iter().enumerate() {
                let effect = if oat {
                    match (val(2 * i + 1), val(2 * i)) {
                        (Some(h), Some(l)) => Some(h - l),
                        _ => None,
                    }
                } else {
                    let (mut sh, mut nh, mut sl, mut nl) = (0.0, 0.0, 0.0, 0.0);
                    for (k, r) in runs.iter().enumerate() {
                        if let Some(v) = val(k) {
                            if r.values[i] > p.nominal {
                                sh += v;
                                nh += 1.0;
                            } else {
                                sl += v;
                                nl += 1.0;
                            }
                        }
                    }
                    (nh > 0.0 && nl > 0.0).then(|| sh / nh - sl / nl)
                };
                out.push(Sens { id: p.id.clone(), key: p.key.clone(), corr: None, effect, share: 0.0 });
            }
            let tot: f64 = out.iter().map(|s| s.effect.unwrap_or(0.0).abs()).sum();
            for s in &mut out {
                s.share = if tot > 0.0 { 100.0 * s.effect.unwrap_or(0.0).abs() / tot } else { 0.0 };
            }
        }
    }
    out
}

/// A compact JSON form of a report for the CLI and the MCP tool (no waveforms).
pub fn report_json(r: &Report) -> Value {
    let part = |p: &TolPart| serde_json::json!({"id": p.id, "key": p.key, "nominal": p.nominal, "tolPct": if p.abs { if p.nominal != 0.0 { p.tol / p.nominal.abs() * 100.0 } else { f64::NAN } } else { p.tol * 100.0 }, "tolAbs": if p.abs { Some(p.tol) } else { None }, "abs": p.abs, "dist": p.dist, "explicit": p.explicit});
    let num = |x: f64| if x.is_finite() { serde_json::json!(x) } else { Value::Null };
    let stats: Vec<Value> = r
        .stats
        .iter()
        .map(|s| {
            serde_json::json!({
                "name": s.name, "unit": s.unit, "nominal": s.nominal, "count": s.count, "mean": num(s.mean), "sigma": num(s.sigma), "min": num(s.min), "max": num(s.max),
                "minRun": s.min_run, "maxRun": s.max_run, "limitMin": s.limit_min, "limitMax": s.limit_max, "pass": s.pass, "yieldPct": s.yield_pct,
            })
        })
        .collect();
    let mut by_name: BTreeMap<String, Value> = BTreeMap::new();
    for (mi, s) in r.stats.iter().enumerate() {
        let mut v: Vec<&Sens> = r.sens[mi].iter().collect();
        v.sort_by(|a, b| b.share.partial_cmp(&a.share).unwrap_or(std::cmp::Ordering::Equal));
        by_name.insert(s.name.clone(), serde_json::to_value(v).unwrap_or(Value::Null));
    }
    serde_json::json!({
        "mode": r.mode, "runs": r.runs.len(), "failedRuns": r.failed_runs, "yieldPct": r.yield_pct,
        "parts": r.parts.iter().map(part).collect::<Vec<_>>(), "measurements": stats, "sensitivity": by_name,
        "nominal": r.nominal.measures,
    })
}

// ------------------------------------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;

    const DIVIDER: &str = r#"{"bsc":1,"name":"div","parts":[
        {"id":"V1","type":"vdc","pins":[[0,0],[0,10]],"p":{"v":10}},
        {"id":"R1","type":"res","pins":[[0,0],[10,0]],"p":{"r":1000}},
        {"id":"R2","type":"res","pins":[[10,0],[10,10]],"p":{"r":1000}},
        {"id":"G","type":"gnd","pins":[[0,10]]}],
      "wires":[[10,10,0,10]],"labels":[{"name":"OUT","at":[10,0]}],"probes":[]}"#;

    fn divider() -> Circuit {
        crate::load(DIVIDER).unwrap_or_else(|d| panic!("{d:?}"))
    }

    fn vout() -> Vec<MeasureDef> {
        vec![MeasureDef { name: "Vout".into(), kind: "final".into(), signal: "V(OUT)".into(), ..Default::default() }]
    }

    fn spec(mode: Mode, n: usize, seed: u64) -> Spec {
        Spec { base: Base::Op, mode, n, seed, metric: 0, keep: false }
    }

    #[test]
    fn defaults_by_kind_and_explicit_values() {
        let mut c = divider();
        let tp = tol_parts(&c);
        // the source is exact, both resistors default to 1 %
        assert_eq!(tp.iter().map(|p| (p.id.as_str(), p.tol)).collect::<Vec<_>>(), vec![("R1", 0.01), ("R2", 0.01)]);
        c.parts[1].p.insert("tol".into(), serde_json::json!(5));
        c.parts[2].p.insert("tol".into(), serde_json::json!(0));
        c.parts[0].p.insert("tol".into(), serde_json::json!("2 %"));
        c.parts[2].p.insert("tolDist".into(), serde_json::json!("uniform"));
        let tp = tol_parts(&c);
        assert_eq!(tp.iter().map(|p| (p.id.as_str(), p.tol)).collect::<Vec<_>>(), vec![("V1", 0.02), ("R1", 0.05)], "tol 0 is exact");
        assert!(tp.iter().all(|p| p.explicit));
    }

    /// 5 V, 1 k and a vendor part of 1 k to ground: every run said 5 V, because the part has no live model and was left out.
    #[test]
    fn a_part_without_a_live_model_is_refused_by_name() {
        let doc = |x1: &str| format!(r#"{{"bsc":1,"name":"t","parts":[{{"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{{"v":5}}}},{{"id":"G1","type":"gnd","pins":[[0,4]]}},
            {{"id":"R1","type":"res","pins":[[0,0],[4,0]],"p":{{"r":1000}}}}{x1}],"wires":[],"labels":[{{"name":"OUT","at":[4,0]}}]}}"#);
        let my = r#""pinout":"A:l B:r","pinmap":[0,1],"model":"MY","modelText":".subckt MY 1 2\nR1 1 2 1k\n.ends\n""#;
        let part = |p: &str| format!(r#",{{"id":"X1","type":"subckt","pins":[[4,0],[0,4]],"p":{{{p}}}}}"#);
        let defs = vec![MeasureDef { name: "out".into(), kind: "value".into(), signal: "V(OUT)".into(), ..Default::default() }];
        let bases = [Base::Op, Base::Tran { stop: 1e-4, max_step: 1e-5 }, Base::Ac { source: "V1".into(), f_start: 10.0, f_stop: 100.0, ppd: 2 }, Base::Dc { source: "V1".into(), start: 0.0, stop: 5.0, step: 1.0 }];
        let c = crate::load(&doc(&part(my))).unwrap();
        for base in &bases {
            for mode in [Mode::Mc, Mode::Worst] {
                let e = run(&c, &Spec { base: base.clone(), mode, n: 3, seed: 1, metric: 0, keep: false }, &defs).expect_err("X1 would be left out");
                assert!(e[0].message == "Tolerance cannot run X1 (MY): no live model." && e[0].parts == ["X1"], "{e:?}");
            }
            assert!(run_base(&c, base).is_err_and(|e| e[0].message == "The built-in engine cannot run X1 (MY): no live model."));
        }
        // a part that only loads its pins computes nothing either
        let nport = crate::load(&doc(&part(&format!(r#"{my},"equiv":{{"type":"nport"}}"#)))).unwrap();
        assert!(check_live(&nport).is_err());
        // with a live model it runs, and is right
        let live = crate::load(&doc(&part(&format!(r#"{my},"equiv":{{"type":"res","p":{{"r":1000}},"pins":[0,1]}}"#)))).unwrap();
        let r = run(&live, &Spec { base: Base::Op, mode: Mode::Mc, n: 3, seed: 1, metric: 0, keep: false }, &defs).unwrap();
        assert!((r.nominal.measures[0].value.unwrap() - 2.5).abs() < 1e-6);
        // a box with no model is left out just the same
        let e = check_live(&crate::load(&doc(&part(r#""pinout":"A:l B:r""#))).unwrap()).expect_err("an empty box");
        assert_eq!(e[0].message, "Tolerance cannot run X1: no live model.");
        // no reason: a probe, a part left out on purpose
        for x in [r#",{"id":"P1","type":"probe","pins":[[4,0]],"p":{}}"#.into(), format!(r#",{{"id":"X1","type":"subckt","bypass":"open","pins":[[4,0],[0,4]],"p":{{{my}}}}}"#)] {
            assert!(check_live(&crate::load(&doc(&x)).unwrap()).is_ok(), "{x}");
        }
    }

    #[test]
    fn same_seed_same_plan_and_different_seed_differs() {
        let c = divider();
        let tp = tol_parts(&c);
        assert_eq!(plan_mc(&tp, 50, 7), plan_mc(&tp, 50, 7));
        assert_ne!(plan_mc(&tp, 50, 7), plan_mc(&tp, 50, 8));
        let a = run(&c, &spec(Mode::Mc, 40, 3), &vout()).unwrap();
        let b = run(&c, &spec(Mode::Mc, 40, 3), &vout()).unwrap();
        let va: Vec<Option<f64>> = a.runs.iter().map(|r| r.measures[0].value).collect();
        let vb: Vec<Option<f64>> = b.runs.iter().map(|r| r.measures[0].value).collect();
        assert_eq!(va, vb, "the same seed gives the same result twice");
    }

    #[test]
    fn draws_stay_inside_the_tolerance_and_have_the_closed_form_sigma() {
        for d in [Dist::Gauss, Dist::Uniform] {
            let mut r = Rng::new(11);
            let xs: Vec<f64> = (0..200_000).map(|_| r.delta(d)).collect();
            assert!(xs.iter().all(|x| x.abs() <= 1.0));
            let mean = xs.iter().sum::<f64>() / xs.len() as f64;
            let sd = (xs.iter().map(|x| (x - mean).cr_powi(2)).sum::<f64>() / xs.len() as f64).sqrt();
            assert!(mean.abs() < 0.005, "{d:?} mean {mean}");
            assert!((sd / sigma_of(d) - 1.0).abs() < 0.01, "{d:?} sigma {sd} vs {}", sigma_of(d));
        }
    }

    /// Vout = 10 R2 / (R1 + R2). With independent R1, R2 of relative sigma s each and R1 = R2: sigma(Vout) = 10 * s / 4 * sqrt(2)
    /// (dV/dR1 = -V/(2 R), dV/dR2 = +V/(2 R) at 5 V, so sigma = 5 * s / 2 * sqrt 2 in volts, to first order).
    #[test]
    fn divider_monte_carlo_sigma_matches_the_analytic_value() {
        let c = divider();
        let r = run(&c, &spec(Mode::Mc, 2000, 42), &vout()).unwrap();
        let s = sigma_of(Dist::Gauss) * 0.01;
        let want = 5.0 * s / 2.0 * 2f64.sqrt();
        let st = &r.stats[0];
        assert_eq!(st.count, 2000);
        assert!((st.sigma / want - 1.0).abs() < 0.05, "sigma {} vs analytic {want}", st.sigma);
        assert!((st.mean - 5.0).abs() < 4.0 * want / (2000f64).sqrt() + 1e-6, "mean {}", st.mean);
        assert_eq!(st.nominal, Some(5.0));
        // the two resistors matter equally
        let sh = &r.sens[0];
        assert!((sh[0].share - 50.0).abs() < 8.0, "{:?}", sh);
        assert!(sh[0].corr.unwrap() < 0.0 && sh[1].corr.unwrap() > 0.0, "R1 lowers Vout, R2 raises it");
    }

    #[test]
    fn worst_case_gives_the_analytic_extremes_exactly() {
        let c = divider();
        let r = run(&c, &spec(Mode::Worst, 0, 0), &vout()).unwrap();
        assert_eq!(r.runs.len(), 4);
        let st = &r.stats[0];
        let hi = 10.0 * 1010.0 / (990.0 + 1010.0);
        let lo = 10.0 * 990.0 / (1010.0 + 990.0);
        assert!((st.max - hi).abs() < 1e-9, "{} vs {hi}", st.max);
        assert!((st.min - lo).abs() < 1e-9, "{} vs {lo}", st.min);
        // the run that makes it is R1 low and R2 high
        let mr = &r.runs[st.max_run.unwrap()];
        assert!((mr.values[0] - 990.0).abs() < 1e-9 && (mr.values[1] - 1010.0).abs() < 1e-9);
    }

    #[test]
    fn many_parts_use_sensitivity_ordered_corners_and_still_find_the_extremes() {
        // a ladder of 10 series resistors with a tap: Vout = 10 * (sum of the lower 4) / (sum of all 10)
        let mut parts = vec![r#"{"id":"V1","type":"vdc","pins":[[0,0],[0,10]],"p":{"v":10}}"#.to_string(), r#"{"id":"G","type":"gnd","pins":[[0,10]]}"#.to_string()];
        for k in 0..10 {
            // R_k between node k and k+1 along x
            let (a, b) = (k * 10, (k + 1) * 10);
            parts.push(format!(r#"{{"id":"R{k}","type":"res","pins":[[{a},0],[{b},0]],"p":{{"r":{}}}}}"#, 1000 + 100 * k));
        }
        let j = format!(
            r#"{{"bsc":1,"name":"lad","parts":[{}],"wires":[[100,0,100,10],[100,10,0,10]],"labels":[{{"name":"OUT","at":[40,0]}}],"probes":[]}}"#,
            parts.join(",")
        );
        let c = crate::load(&j).unwrap_or_else(|d| panic!("{d:?}"));
        assert_eq!(tol_parts(&c).len(), 10);
        let r = run(&c, &spec(Mode::Worst, 0, 0), &vout()).unwrap();
        // 2*10 one-at-a-time + 2*10 nested
        assert_eq!(r.runs.len(), 40);
        // the exact extremes: lower four resistors (R0..R3, tap at node 4 from the top) ... compute by brute force over 2^10 corners
        let vals: Vec<f64> = (0..10).map(|k| 1000.0 + 100.0 * k as f64).collect();
        let mut best = (f64::INFINITY, f64::NEG_INFINITY);
        for m in 0..1u32 << 10 {
            let rr: Vec<f64> = (0..10).map(|k| vals[k] * if m >> k & 1 == 1 { 1.01 } else { 0.99 }).collect();
            // node 4 sits after R0..R3 from the source, so Vout = 10 * (R4..R9) / total
            let total: f64 = rr.iter().sum();
            let low: f64 = rr[4..].iter().sum();
            let v = 10.0 * low / total;
            best = (best.0.min(v), best.1.max(v));
        }
        let st = &r.stats[0];
        assert!((st.max - best.1).abs() < 1e-9, "max {} vs brute force {}", st.max, best.1);
        assert!((st.min - best.0).abs() < 1e-9, "min {} vs brute force {}", st.min, best.0);
    }

    #[test]
    fn zero_tolerance_gives_the_nominal_run_bit_for_bit() {
        let mut c = divider();
        for p in c.parts.iter_mut().filter(|p| p.kind == "res") {
            p.p.insert("tol".into(), serde_json::json!(0));
        }
        assert!(tol_parts(&c).is_empty());
        let mut s = spec(Mode::Mc, 5, 1);
        s.base = Base::Tran { stop: 1e-3, max_step: 1e-5 };
        s.keep = true;
        let r = run(&c, &s, &[]).unwrap();
        let w0 = match r.nominal.out.as_ref().unwrap() { Out::Waves(w) => w.clone(), _ => unreachable!() };
        for run in &r.runs {
            let Out::Waves(w) = run.out.as_ref().unwrap() else { unreachable!() };
            assert_eq!(w.t.iter().map(|x| x.to_bits()).collect::<Vec<_>>(), w0.t.iter().map(|x| x.to_bits()).collect::<Vec<_>>());
            for (a, b) in w.series.iter().zip(&w0.series) {
                assert_eq!(a.values.iter().map(|x| x.to_bits()).collect::<Vec<_>>(), b.values.iter().map(|x| x.to_bits()).collect::<Vec<_>>(), "{}", a.name);
            }
        }
    }

    #[test]
    fn yield_counts_runs_inside_the_limits() {
        let c = divider();
        let mut d = vout();
        // Vout sigma is 2.5 * s * sqrt 2 volts (s = relative sigma of one resistor): a +-1 sigma window keeps about 68 %
        let sg = 2.5 * sigma_of(Dist::Gauss) * 0.01 * 2f64.sqrt();
        d[0].min = Some(5.0 - sg);
        d[0].max = Some(5.0 + sg);
        let r = run(&c, &spec(Mode::Mc, 1000, 5), &d).unwrap();
        let y = r.yield_pct.unwrap();
        assert!(y > 55.0 && y < 82.0, "{y}");
        assert_eq!(r.stats[0].yield_pct, Some(y));
        // limits wider than the worst case: every run passes
        d[0].min = Some(4.9);
        d[0].max = Some(5.1);
        assert_eq!(run(&c, &spec(Mode::Mc, 200, 5), &d).unwrap().yield_pct, Some(100.0));
    }

    #[test]
    fn ac_tolerance_of_an_rc_filter_moves_the_corner() {
        let j = r#"{"bsc":1,"name":"rc","parts":[
          {"id":"V1","type":"vsin","pins":[[0,0],[0,10]],"p":{"amp":1,"freq":1000}},
          {"id":"R1","type":"res","pins":[[0,0],[10,0]],"p":{"r":1000}},
          {"id":"C1","type":"cap","pins":[[10,0],[10,10]],"p":{"c":1.5915494309e-7}},
          {"id":"G","type":"gnd","pins":[[0,10]]}],
          "wires":[[10,10,0,10]],"labels":[{"name":"OUT","at":[10,0]}],"probes":[]}"#;
        let c = crate::load(j).unwrap();
        let tp = tol_parts(&c);
        assert_eq!(tp.iter().map(|p| p.tol).collect::<Vec<_>>(), vec![0.01, 0.10]);
        let defs = vec![MeasureDef { name: "fc".into(), kind: "bw3db".into(), signal: "V(OUT)".into(), ..Default::default() }];
        let mut s = spec(Mode::Worst, 0, 0);
        s.base = Base::Ac { source: "V1".into(), f_start: 10.0, f_stop: 1e6, ppd: 100 };
        let r = run(&c, &s, &defs).unwrap();
        // the corner is 1 / (2 pi R C): worst case R and C both low is 1 / (0.99 * 0.9) of nominal, both high 1 / (1.01 * 1.1)
        let fc0 = 1.0 / (2.0 * std::f64::consts::PI * 1000.0 * 1.5915494309e-7);
        let st = &r.stats[0];
        assert!((st.max / (fc0 / (0.99 * 0.9)) - 1.0).abs() < 0.01, "{} vs {}", st.max, fc0 / (0.99 * 0.9));
        assert!((st.min / (fc0 / (1.01 * 1.1)) - 1.0).abs() < 0.01, "{}", st.min);
        // the capacitor matters more than the resistor
        let sh = &r.sens[0];
        assert!(sh.iter().find(|s| s.id == "C1").unwrap().share > sh.iter().find(|s| s.id == "R1").unwrap().share);
    }

    #[test]
    fn a_bad_request_is_refused_and_failures_are_results() {
        let c = divider();
        assert!(run(&c, &spec(Mode::Mc, 0, 1), &vout()).is_err());
        assert!(run(&c, &spec(Mode::Mc, MAX_RUNS + 1, 1), &vout()).is_err());
        let mut s = spec(Mode::Mc, 3, 1);
        s.base = Base::Ac { source: "NOPE".into(), f_start: 1.0, f_stop: 10.0, ppd: 5 };
        assert!(run(&c, &s, &vout()).is_err(), "a nominal run that fails stops the analysis");
    }
}
