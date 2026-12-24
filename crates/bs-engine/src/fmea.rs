//! Single-fault FMEA (failure analysis stage 1, plan 3.2): run the base circuit, then every mode the failure-mode
//! table gives for every part, one fault at a time, on a copy of the circuit, and judge each run through the same
//! measurements and PASS/FAIL limits the Tolerance analysis uses.
//!
//! The runner is a sibling of [`crate::tolerance::run`], not a caller of it: the tolerance `Spec` cannot express "a
//! different transform per run". It reuses the same building blocks and the same guarantees:
//!
//! * the thread pool of [`crate::threads`], capped at [`crate::tolerance::MAX_JOBS`] (6), results collected in plan
//!   order, so one thread and six threads give the same report; every job carries the call's `run_state` owner into
//!   its worker thread, so a timeout watchdog stops the whole fault pool;
//! * `SplitMix64` seeds (`seed`, default 1) are carried and echoed; the fixed transforms and factors make the result
//!   seed-independent, and the field is where a randomised factor would draw from;
//! * the plan is ordered by `rate x share` (descending, stable tie-break part id then mode) before it runs, so a
//!   cancelled run keeps the likely faults (the window cancels by terminating its workers and keeps every finished
//!   run);
//! * the base run comes first: a nominal failure is a refusal for the whole call, never thousands of identical rows;
//! * the circuit and its document are never written: every fault is applied to a copy by
//!   [`crate::failure_modes::apply`].
//!
//! Severity, from the faulted run (plan 3.2) and, in stage 2, from the last circuit of the damage chain:
//!
//! * 0 no effect: every limited measurement PASSes and every measurement moved at most `band` % of nominal;
//! * 1 degraded: all PASS, a measurement moved more than `band` %, or a new `W_OVER_*` warning appeared;
//! * 2 fails spec: any measurement `pass == Some(false)` (a limit on a missing value FAILs);
//! * 3 destructive (stage 2, E3): the fault destroyed at least one further part (its derating figure went over its
//!   rating) and the last circuit of the chain was judged. It overrides 0/1/2, even when the last circuit passes every
//!   limit, because the destruction happened;
//! * 4 no solution / unphysical: the faulted circuit, or a cascade step, cannot be loaded or solved, or a new
//!   `W_UNPHYSICAL` warning appeared. The row keeps `diagnostic`; a run that could not be judged has no values.
//!
//! Stage 2 follows the damage (BRIEF-E3 section 2): the nominal analysis is derated once, then a fault that pushes a
//! part over a rating destroys it; the destroyed parts' overstress modes (the table's `overstress` entries, or a part's
//! own `"overstress"` note) are applied on top of the fault in one step, the circuit runs again, and so on until nothing
//! new smokes or `maxDepth` steps (default 3; 0 is stage 1 only). A part fails once; several parts that smoke in one run
//! fail together. The row gets the `cascade` list and its measurements are judged on the last circuit, never on the step
//! that spotted the next part. A chain cut at `maxDepth` while a part is still smoking keeps severity 3 and gets one
//! `W_CASCADE_DEPTH` warning naming that part and the argument to raise.
//!
//! A mode the part cannot carry (a pin the part does not have, a parameter it does not set, no ESR to raise) is not a
//! severity: the transform never runs, so the row has `severity: None`, keeps the refusal in `diagnostic`, has no
//! measurements, and is counted in [`FmeaSummary::unsupported`]. It is not severity 4 and not a failed run, and it
//! stays in the report so nothing is silently dropped (survey 8.2). Level 4 is kept for a fault that was applied but
//! could not be solved or judged.
//!
//! A measurement without `min`/`max` is reported as "not judged" (`pass: None`); the row still gets its severity from
//! the limited ones. Detector measurements are stage-3 data: `MeasureDef` has no `detector` field in this release, so
//! `detected` is `None` and `detector` is false for every measurement (docs/AGENT_API.md says so).
//!
//! Stage 3 (E4) turns the rows into a first-order failure probability over a mission time: [`FmeaOptions::mission_hours`]
//! (hours, 0 = off) adds [`FmeaReport::probability`], computed by [`crate::probability::from_rows`] from the same rows.
//! A row counts when a run found a failure (severity 2 or 3; severity 3 counts once, for the part whose fault caused it,
//! and a destroyed part is not added again), the part's rate is its real `fit` (never the row's 1.0 ordering fallback),
//! and the parts are independent and in series. The block is a lower bound: parts with no data or no rate and rows that
//! could not be judged are left out and named.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::circuit::{Circuit, Part};
use crate::diag::{codes, Diag, Severity};
use crate::failure_modes::{self, Fault, ModeRow, PartModes};
use crate::measure::{self, MeasureDef, MeasureResult};
use crate::probability::{self, ProbabilityReport};
use crate::stress;
use crate::threads;
use crate::tolerance::{self, Base, Out, RunResult};
use crate::types::{OpResult, Waves};

/// Most failure runs one call accepts (the nominal run is one more, and every fault can add up to `max_depth` cascade
/// analyses on top). A larger plan is refused unless `force`.
pub const MAX_RUNS: usize = 2000;

/// The default number of cascade steps after the first fault (BRIEF-E3 section 2.3).
pub const DEFAULT_MAX_DEPTH: usize = 3;

/// The derating limit the cascade hands [`stress::derate`]. Only `SMOKE` (over 100 % of a rating) starts a step, so the
/// limit value does not move a cascade; it is P4's 80 % default.
pub const CASCADE_LIMIT_PCT: f64 = 80.0;

/// The warning code of a chain cut at `maxDepth` while a part is still over its rating (E3 stage 2).
pub const W_CASCADE_DEPTH: &str = "W_CASCADE_DEPTH";

/// The rating notes the stress module reads (top-level part fields, never `p`: `stress::rating`).
pub const RATING_KEYS: &[&str] = &["prated", "vwork", "iwork", "ifmax", "vrmax", "vmax", "imax", "pmax", "tjmax"];

/// The request of one FMEA run.
#[derive(Clone, Debug)]
pub struct FmeaOptions {
    /// The analysis each run repeats (op, tran, ac, dc).
    pub base: Base,
    /// Random seed, echoed. The shipped transforms are fixed, so it does not move a result today; a randomised drift
    /// factor would draw from it.
    pub seed: u64,
    /// Severity 0/1 threshold: a measurement that moved more than this percent of nominal is "degraded".
    pub band: f64,
    /// Run at most this many faults (the plan is already ordered by rate x share). `None` runs the whole plan.
    pub max_faults: Option<usize>,
    /// Only these transform names ("open", "short", "pin_open", ...); empty = every mode the table gives.
    pub modes: Vec<String>,
    /// Allow a plan over [`MAX_RUNS`].
    pub force: bool,
    /// Cascade steps after the first fault (stage 2, E3): 0 runs stage 1 only (no derating, no cascade), the default is
    /// [`DEFAULT_MAX_DEPTH`].
    pub max_depth: usize,
    /// Why the cascade was not checked at all (the accurate/vendor deck refusal, set by the CLI): every row says so in
    /// `cascade_note`, no derating runs and no row can be severity 3.
    pub cascade_refusal: Option<String>,
    /// Mission time in hours for the first-order failure probability (stage 3, E4): 0 (the default) is off. A value over
    /// 0 adds [`FmeaReport::probability`], the `probability` JSON block and the CSV's `pFail` column. It needs every
    /// failure mode (`max_faults` must be `None`), at least one measurement and at least one part with failure data.
    pub mission_hours: f64,
    /// The declared reliability structure (E4b): groups of parts in parallel or k-of-n, in series with each other and
    /// with every part no group names. `None` (the default) is E4's flat series model.
    pub structure: Option<probability::Structure>,
    /// The mission temperature (degC) the rates are scaled to (E4b): `None` (the default) resolves per part from its own
    /// model temperature, else the circuit temperature (`sim.temp`), else the table's 40 C reference. It scales the
    /// estimate's rates only; the fault runs keep the circuit's temperature.
    pub temperature: Option<f64>,
    /// A part fails in a cascade above this share of a rating: 1 (the default) is over 100 %, 0.8 counts a part as failed
    /// above 80 % of its rating.
    pub fails_at: f64,
    /// The declared input bracket factor (E4b): 1 (the default) is off; over 1 recomputes every part's rate at
    /// `lambda / spread` and `lambda * spread` and gives the low/high system figures. An input bracket, never a
    /// confidence interval.
    pub rate_spread: f64,
}

impl Default for FmeaOptions {
    fn default() -> FmeaOptions {
        FmeaOptions {
            base: Base::Op,
            seed: 1,
            band: 1.0,
            max_faults: None,
            modes: Vec::new(),
            force: false,
            max_depth: DEFAULT_MAX_DEPTH,
            cascade_refusal: None,
            mission_hours: 0.0,
            structure: None,
            temperature: None,
            rate_spread: 1.0,
            fails_at: 1.0,
        }
    }
}

/// Counts over the rows, for the summary line.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FmeaSummary {
    pub level_0: usize,
    pub level_1: usize,
    pub level_2: usize,
    /// Destructive rows (stage 2, E3): the cascade destroyed at least one further part and the last circuit was judged.
    pub level_3: usize,
    pub level_4: usize,
    /// Rows whose transform does not apply to the part (no run, no severity): "unsupported", never level 4.
    pub unsupported: usize,
    /// Measurements with no limits (reported as "not judged") over all rows.
    pub not_judged: usize,
    /// New stress warnings (`W_OVER_*`, `W_UNPHYSICAL`) over all rows, plus the `W_CASCADE_DEPTH` cut lines.
    pub warnings: usize,
    /// Rows whose run could not be judged (severity 4: load error, engine error or a new `W_UNPHYSICAL`).
    pub failed_runs: usize,
}

/// One destroyed part and the overstress failure applied for it (stage 2, E3). The `step` is 1-based: step 1 is the
/// first overstress failure applied after the first fault.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CascadeStep {
    /// 1-based step: the destruction wave after the first fault.
    pub step: usize,
    /// The part that was destroyed ("R2").
    pub part: String,
    /// Its kind ("res").
    pub kind: String,
    /// The rating key the run went over: "prated", "vwork", "vmax", ...
    pub rating: String,
    /// The figure reached, in the rating's unit (W, V or A).
    pub value: f64,
    /// The rating itself.
    pub rating_value: f64,
    /// `100 * value / rating_value` (the derating report's percent).
    pub pct: f64,
    /// The transform applied: "open", "short" or "pin_short".
    pub mode: String,
}

/// One measurement of one faulted run against the nominal run.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FmeaMeasure {
    pub name: String,
    pub kind: String,
    /// The normal run's value of the same measurement.
    pub nominal: Option<f64>,
    /// The faulted value (`None` when it cannot be measured or the run failed).
    pub value: Option<f64>,
    pub unit: String,
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// Some(true) PASS, Some(false) FAIL, None no limits ("not judged").
    pub pass: Option<bool>,
    /// `value - nominal` when both exist.
    pub delta: Option<f64>,
    /// `100 * delta / nominal` when both exist and nominal is not 0.
    pub delta_pct: Option<f64>,
    /// A detector measurement (stage 3). Always false today: `MeasureDef` carries no detector field yet.
    pub detector: bool,
}

/// Why a table row does not fit one part: the `E_PARAM` diagnostic text. A small Display type (not a bare `String`)
/// so the plan keeps a typed error and the lint ratchet stays flat.
#[derive(Clone, Debug)]
struct Refusal(String);

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// One fault of the plan, after a fault row was expanded and ordered.
#[derive(Clone, Debug)]
struct PlannedFault {
    part: String,
    kind: String,
    mode: String,
    pins: Vec<String>,
    share: f64,
    rate_fit: f64,
    source: String,
    /// The transform, or why this row does not fit the part (a refusal row).
    fault: Result<Fault, Refusal>,
}

impl PlannedFault {
    /// Ordering weight: generic rate x share of the kind's failures. Higher runs first.
    fn prior(&self) -> f64 {
        self.rate_fit * self.share
    }
}

/// One row of the FMEA table.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FmeaRow {
    pub part: String,
    pub kind: String,
    pub mode: String,
    /// The expanded pin names of a `pin_open` / `pin_short` row, else empty.
    pub pins: Vec<String>,
    pub share: f64,
    /// Generic rate of the part (FIT, 1e-9/h), the table's when the part sets none. Ordering only; the mission-time
    /// probability uses the part's real rate (`failure_modes::PartModes.fit`), never this 1.0 fallback.
    pub rate_fit: f64,
    pub source: String,
    /// `Some(0)`, `Some(1)`, `Some(2)`, `Some(3)` or `Some(4)` (3 is the stage-2 destructive cascade); `None` when the
    /// transform does not apply to this part ("unsupported"), with `diagnostic` saying why.
    pub severity: Option<u8>,
    /// Detector measurements: stage 3; `None` ("not set") until `MeasureDef` has the field.
    pub detected: Option<bool>,
    pub measurements: Vec<FmeaMeasure>,
    /// New stress warnings, as "W_OVER_POWER R2" strings, plus the one `W_CASCADE_DEPTH` line of a cut chain.
    pub warnings: Vec<String>,
    /// Why the row has no severity: the transform refusal (unsupported) or the load/engine error (severity 4).
    pub diagnostic: Option<String>,
    /// Stage 2: the parts the cascade destroyed, in the order the steps were applied (empty when nothing was destroyed
    /// or the cascade was not run).
    #[serde(default)]
    pub cascade: Vec<CascadeStep>,
    /// Stage 2: why the cascade was not checked ("cascade not checked: ..." on every row of a refused circuit, or an AC
    /// analysis), else `None`. An empty `cascade` with no note means the cascade ran and nothing burned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cascade_note: Option<String>,
}

/// The result of one FMEA call.
#[derive(Clone, Debug)]
pub struct FmeaReport {
    pub rows: Vec<FmeaRow>,
    /// The normal run (no fault): the reference values of every measurement.
    pub nominal: RunResult,
    /// Faults the table's rows give for this circuit (before `max_faults`).
    pub faults_planned: usize,
    /// Faults this call attempted (after `max_faults`); one row each, unsupported rows included.
    pub faults_run: usize,
    /// Rows whose run could not be judged (severity 4).
    pub failed_runs: usize,
    /// Rows whose transform does not apply to the part (no run): counted in `summary.unsupported`, not a failed run.
    pub unsupported: usize,
    /// Parts that are not drawing aids (ground symbols, probes, labels).
    pub parts_total: usize,
    /// Parts with at least one failure-mode row.
    pub parts_with_data: usize,
    /// Parts with no failure data, in circuit order (the summary lists them).
    pub no_failure_data: Vec<String>,
    /// Where the failure data came from: "part", "family" or "kind" (a part's own `fm` note wins over its family,
    /// which wins over its kind), and "none" for no failure data.
    pub defaults: BTreeMap<String, usize>,
    /// Parts without any rating note (top-level `prated`, `vmax`, ...): the stress half of severity 1 cannot fire
    /// for them, and no cascade can start from them (a cascade needs a rating). A green FMEA of an unrated circuit is
    /// therefore not "no risk".
    pub no_rating: Vec<String>,
    pub summary: FmeaSummary,
    /// Seed echoed from the request.
    pub seed: u64,
    /// Cascade steps this call allowed after each fault ([`FmeaOptions::max_depth`]), echoed for the JSON.
    pub max_depth: usize,
    /// Cascade analyses this call actually ran (the first faulted run is not one; a refused or stage-1 run is 0).
    pub cascade_runs: usize,
    /// The first-order failure probability over [`FmeaOptions::mission_hours`] (stage 3), `Some` only when that is over 0.
    pub probability: Option<ProbabilityReport>,
    /// Wall seconds of the nominal run (for the pre-run estimate; not part of [`report_json`]).
    pub nominal_sec: f64,
}

// ------------------------------------------------------------------------------------------------ the plan

fn diag_text(d: &Diag) -> String {
    let text = format!("{} {}", d.message, d.fix);
    text.trim().to_string()
}

fn first_error(d: &[Diag]) -> Option<String> {
    d.iter().find(|x| x.severity == Severity::Error).map(diag_text)
}

/// The failure-mode rows that do not fit their part still get a row: the diagnostic is the row's reason.
fn row_pins(row: &ModeRow) -> Vec<String> {
    let mut pins = row.pins.clone().unwrap_or_default();
    if pins.is_empty() {
        if let Some(pin) = row.pin.as_ref().filter(|p| !p.trim().is_empty()) {
            pins.push(pin.clone());
        }
    }
    pins
}

fn pin_name(p: &Part, index: usize) -> String {
    crate::params::pin_name_of(p, index)
}

/// The faults of one table row, each with its own pins (a `pin_open` row with three pins gives three runs).
fn expand_row(p: &Part, row: &ModeRow) -> Result<Vec<(Fault, Vec<String>)>, Diag> {
    let faults = failure_modes::faults_for_row(p, row)?;
    Ok(faults
        .into_iter()
        .map(|f| {
            let pins = match &f {
                Fault::PinOpen { pin, .. } => vec![pin_name(p, *pin)],
                Fault::PinShort { a, b, .. } => vec![pin_name(p, *a), pin_name(p, *b)],
                _ => Vec::new(),
            };
            (f, pins)
        })
        .collect())
}

/// The ordered plan: every part the table resolves, each row expanded to its faults, sorted by rate x share.
fn build_plan(c: &Circuit, opts: &FmeaOptions) -> Result<(Vec<PlannedFault>, Vec<PartModes>), Vec<Diag>> {
    if !(opts.band.is_finite() && opts.band >= 0.0) {
        return Err(vec![Diag::error(codes::E_PARAM, format!("The severity band must be a number of percent from 0 up, got {}.", opts.band), "Use for example 1 (1 % of nominal).")]);
    }
    for m in &opts.modes {
        if !failure_modes::KNOWN_TRANSFORMS.contains(&m.as_str()) {
            return Err(vec![Diag::error(
                codes::E_PARAM,
                format!("`{m}` is not a failure mode this engine has."),
                format!("Use one of: {}.", failure_modes::KNOWN_TRANSFORMS.join(", ")),
            )]);
        }
    }
    let resolved = failure_modes::resolve(c);
    let mut plan: Vec<PlannedFault> = Vec::new();
    for pm in &resolved {
        let Some(p) = c.part(&pm.part) else { continue };
        for row in &pm.modes {
            if !opts.modes.is_empty() && !opts.modes.iter().any(|m| m == &row.mode) {
                continue;
            }
            let rate = pm.fit.unwrap_or(1.0);
            match expand_row(p, row) {
                Ok(faults) => {
                    let n = faults.len().max(1) as f64;
                    for (fault, pins) in faults {
                        plan.push(PlannedFault {
                            part: pm.part.clone(),
                            kind: pm.kind.clone(),
                            // the expanded row's mode is the fault's own mode (the table row and the fault agree)
                            mode: fault.mode().to_string(),
                            pins,
                            share: row.share / n,
                            rate_fit: rate,
                            source: row.source.clone(),
                            fault: Ok(fault),
                        });
                    }
                }
                Err(d) => plan.push(PlannedFault {
                    part: pm.part.clone(),
                    kind: pm.kind.clone(),
                    mode: row.mode.clone(),
                    pins: row_pins(row),
                    share: row.share,
                    rate_fit: rate,
                    source: row.source.clone(),
                    fault: Err(Refusal(diag_text(&d))),
                }),
            }
        }
    }
    // rate x share, then a fixed tie-break so one thread and six threads build the same plan. The stable tie-break
    // also makes a cancelled run keep the likely faults in a repeatable order.
    plan.sort_by(|a, b| {
        b.prior()
            .total_cmp(&a.prior())
            .then_with(|| a.part.cmp(&b.part))
            .then_with(|| a.mode.cmp(&b.mode))
            .then_with(|| a.pins.cmp(&b.pins))
    });
    Ok((plan, resolved))
}

// ------------------------------------------------------------------------------------------------ warnings

fn stress_warnings(c: &Circuit, out: &Out) -> Vec<Diag> {
    match out {
        Out::Op(o) => crate::stress::check_op(c, o),
        Out::Waves(w) => crate::stress::check_waves(c, w),
        Out::Ac(_) => Vec::new(),
    }
}

fn warning_key(d: &Diag) -> String {
    let mut parts = d.parts.clone();
    parts.sort();
    format!("{}|{}", d.code, parts.join(","))
}

fn warning_text(d: &Diag) -> String {
    if d.parts.is_empty() {
        d.code.clone()
    } else {
        format!("{} {}", d.code, d.parts.join(","))
    }
}

fn relevant_warning(code: &str) -> bool {
    code.starts_with("W_OVER") || code == codes::W_UNPHYSICAL
}

// ------------------------------------------------------------------------------------------------ one run

struct Outcome {
    measurements: Vec<FmeaMeasure>,
    /// `Some(0|1|2|3|4)` for a judged or failed run, `None` for a transform that does not apply (unsupported).
    severity: Option<u8>,
    warnings: Vec<String>,
    diagnostic: Option<String>,
    /// Stage 2: the destroyed parts and the overstress failures applied, in step order.
    cascade: Vec<CascadeStep>,
    /// Stage 2: why the cascade was not checked (vendor refusal, AC analysis), else `None`.
    cascade_note: Option<String>,
    /// Stage 2: cascade analyses this row ran.
    cascade_runs: usize,
}

fn measure_row(def: &MeasureDef, nominal: Option<f64>, r: &MeasureResult) -> FmeaMeasure {
    let delta = match (r.value, nominal) {
        (Some(v), Some(n)) => Some(v - n),
        _ => None,
    };
    let delta_pct = match (delta, nominal) {
        (Some(d), Some(n)) if n != 0.0 && n.is_finite() => Some(100.0 * d / n),
        _ => None,
    };
    FmeaMeasure { name: def.name.clone(), kind: def.kind.clone(), nominal, value: r.value, unit: r.unit.clone(), min: r.min, max: r.max, pass: r.pass, delta, delta_pct, detector: false }
}

/// A measurement that moved more than `band` % of nominal.
fn moved(m: &FmeaMeasure, band: f64) -> bool {
    match (m.value, m.nominal) {
        (Some(v), Some(n)) if n != 0.0 && n.is_finite() => ((v - n) / n * 100.0).abs() > band,
        // a nominal 0 that moved at all has no percentage; count it as moved
        (Some(v), Some(n)) => v != n,
        _ => false,
    }
}

/// Every measurement with no value and the diagnostic in its note (a run, or a cascade step, that could not be judged).
fn unjudged_measures(defs: &[MeasureDef], nominal: &[Option<f64>], diagnostic: &str) -> Vec<FmeaMeasure> {
    defs.iter()
        .enumerate()
        .map(|(i, d)| {
            let r = MeasureResult { name: d.name.clone(), kind: d.kind.clone(), value: None, unit: String::new(), pass: measure::verdict(None, d.min, d.max), min: d.min, max: d.max, note: Some(diagnostic.to_string()) , phase: None };
            measure_row(d, nominal.get(i).copied().flatten(), &r)
        })
        .collect()
}

/// A run that could not be judged (severity 4), with no values and the reason.
fn unjudged(defs: &[MeasureDef], nominal: &[Option<f64>], diagnostic: String) -> Outcome {
    Outcome { measurements: unjudged_measures(defs, nominal, &diagnostic), severity: Some(4), warnings: Vec::new(), diagnostic: Some(diagnostic), cascade: Vec::new(), cascade_note: None, cascade_runs: 0 }
}

/// A cascade step that could not be applied or judged: severity 4 with the step in the diagnostic; the steps already
/// applied stay in the row.
fn unjudged_chain(defs: &[MeasureDef], nominal: &[Option<f64>], chain: Chain) -> Outcome {
    let failure = chain.failure.unwrap_or_else(|| "The cascade run could not be judged.".to_string());
    Outcome { measurements: unjudged_measures(defs, nominal, &failure), severity: Some(4), warnings: Vec::new(), diagnostic: Some(failure), cascade: chain.steps, cascade_note: None, cascade_runs: chain.runs }
}

/// A transform that does not apply to the part: no run, no measurement, no severity. The diagnostic is the reason and
/// the summary counts the row as unsupported (plan 3.2 keeps level 4 for a run that could not be judged).
fn unsupported(diagnostic: String) -> Outcome {
    Outcome { measurements: Vec::new(), severity: None, warnings: Vec::new(), diagnostic: Some(diagnostic), cascade: Vec::new(), cascade_note: None, cascade_runs: 0 }
}

/// Stage 1's severity from the last circuit's measurements and new warnings (plan 3.2).
fn e2_severity(new_warnings: &[Diag], measurements: &[FmeaMeasure], band: f64) -> (Option<u8>, Option<String>) {
    let unphysical = new_warnings.iter().find(|d| d.code == codes::W_UNPHYSICAL);
    let failed = measurements.iter().any(|m| m.pass == Some(false));
    let moved = measurements.iter().any(|m| moved(m, band));
    let over = new_warnings.iter().any(|d| d.code.starts_with("W_OVER"));
    if let Some(u) = unphysical {
        (Some(4), Some(diag_text(u)))
    } else if failed {
        (Some(2), None)
    } else if moved || over {
        (Some(1), None)
    } else {
        (Some(0), None)
    }
}

// ------------------------------------------------------------------------------------------------ stage 2

/// The running circuit after a cascade, with the steps it took.
struct Chain {
    circuit: Circuit,
    out: Out,
    steps: Vec<CascadeStep>,
    runs: usize,
    /// The part still over its rating when the chain was cut at `maxDepth`.
    cut: Option<String>,
    /// A step that could not be applied, loaded or solved: severity 4 with the step and the reason.
    failure: Option<String>,
}

/// One part a derating report finds `SMOKE` over a rating, before its overstress transform is built.
struct Destroyed {
    part: String,
    kind: String,
    key: &'static str,
    value: f64,
    rating: f64,
    pct: f64,
}

/// The op and the recorded run a finished result gives `stress::derate`: the same analysis window the stress warnings
/// use. The nominal run and every cascade run are derated with exactly the analysis the FMEA repeats, never an extra op.
fn derate_input(out: &Out) -> (Option<&OpResult>, Option<&Waves>) {
    match out {
        Out::Op(o) => (Some(o), None),
        Out::Waves(w) => (None, Some(w)),
        Out::Ac(_) => (None, None),
    }
}

/// The relevant stress warnings this run creates that the nominal run did not have.
fn new_stress_warnings(c: &Circuit, out: &Out, base_warnings: &BTreeSet<String>) -> Vec<Diag> {
    stress_warnings(c, out).into_iter().filter(|d| relevant_warning(&d.code) && !base_warnings.contains(&warning_key(d))).collect()
}

/// Parts `SMOKE` in this run that are neither already destroyed (`already`) nor `SMOKE` at nominal, in the derating
/// report's order (worst percent first, then part, then rating key), one entry per part: the worst rating it went over.
/// Whether a derating row destroys its part: `SMOKE` (over 100 % of the rating) at the default `fails_at` of 1, else a
/// rated row over `fails_at` times its rating.
fn fails(row: &stress::DeratingRow, fails_at: f64) -> bool {
    use stress::DeratingState as St;
    if fails_at == 1.0 {
        return row.state == St::Smoke;
    }
    matches!(row.state, St::Pass | St::Derate | St::Smoke) && row.percent > 100.0 * fails_at
}

fn destroyed_parts(c: &Circuit, out: &Out, already: &BTreeSet<String>, fails_at: f64) -> Vec<Destroyed> {
    let (op, waves) = derate_input(out);
    let (_, rows) = stress::derate(c, op, waves, CASCADE_LIMIT_PCT);
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut parts = Vec::new();
    for row in &rows {
        if !fails(row, fails_at) || already.contains(&row.part) || !seen.insert(row.part.as_str()) {
            continue;
        }
        parts.push(Destroyed { part: row.part.clone(), kind: row.kind.clone(), key: row.key, value: row.value, rating: row.rating, pct: row.percent });
    }
    parts
}

/// Follow the damage after the first fault: apply every newly destroyed part's overstress mode in one step, run the
/// base analysis again, derate it, and repeat until nothing new smokes or `maxDepth` steps were taken. A part never
/// fails twice (the root fault's part and every part already `SMOKE` at nominal are never destroyed).
fn follow_damage(c: &Circuit, mut fc: Circuit, mut out: Out, root: &str, nominal_smoke: &BTreeSet<String>, opts: &FmeaOptions, base_warnings: &BTreeSet<String>) -> Chain {
    let mut steps = Vec::new();
    let mut runs = 0usize;
    let mut cut = None;
    let mut failure = None;
    let mut already: BTreeSet<String> = nominal_smoke.clone();
    already.insert(root.to_string());
    let mut next = destroyed_parts(&fc, &out, &already, opts.fails_at);
    let mut step = 0usize;
    while !next.is_empty() {
        if step >= opts.max_depth {
            cut = next.first().map(|d| d.part.clone());
            break;
        }
        step += 1;
        for cand in &next {
            let fault = match fc.part(&cand.part).map(|p| failure_modes::overstress_fault(c, p, cand.key)) {
                Some(Ok(fault)) => fault,
                Some(Err(d)) => {
                    failure = Some(format!("cascade step {step}: {}", diag_text(&d)));
                    break;
                }
                None => {
                    failure = Some(format!("cascade step {step}: {} is not in the circuit", cand.part));
                    break;
                }
            };
            match failure_modes::apply(&fc, &fault) {
                Ok(next_fc) => fc = next_fc,
                Err(d) => {
                    failure = Some(format!("cascade step {step}: {}", diag_text(&d)));
                    break;
                }
            }
            already.insert(cand.part.clone());
            steps.push(CascadeStep {
                step,
                part: cand.part.clone(),
                kind: cand.kind.clone(),
                rating: cand.key.to_string(),
                value: cand.value,
                rating_value: cand.rating,
                pct: cand.pct,
                mode: fault.mode().to_string(),
            });
        }
        if failure.is_some() {
            break;
        }
        // a cascade transform can leave the circuit unloadable (a floating net after the destroyed part leaves)
        if let Some(e) = first_error(&fc.diags) {
            failure = Some(format!("cascade step {step}: {e}"));
            break;
        }
        runs += 1;
        out = match tolerance::run_base(&fc, &opts.base) {
            Ok(o) => o,
            Err(d) => {
                failure = Some(format!("cascade step {step}: {}", first_error(&d).unwrap_or_else(|| "the cascade run did not solve".into())));
                break;
            }
        };
        if let Some(u) = new_stress_warnings(&fc, &out, base_warnings).iter().find(|d| d.code == codes::W_UNPHYSICAL) {
            failure = Some(format!("cascade step {step}: {}", diag_text(u)));
            break;
        }
        next = destroyed_parts(&fc, &out, &already, opts.fails_at);
    }
    Chain { circuit: fc, out, steps, runs, cut, failure }
}

/// Why the cascade cannot be checked on this request at all (an accurate/vendor deck, an AC analysis with no rating
/// figures), else `None`. `maxDepth` 0 is handled before this: stage 1 has no cascade to check.
fn cascade_not_checked(opts: &FmeaOptions) -> Option<String> {
    if let Some(refusal) = &opts.cascade_refusal {
        return Some(format!("cascade not checked (E_MODEL): {refusal}"));
    }
    if matches!(opts.base, Base::Ac { .. }) {
        return Some("cascade not checked: the AC analysis has no rating figures".to_string());
    }
    None
}

/// One fault: transform on a copy, run the base analysis, follow the damage (stage 2), judge the last circuit through
/// the measurements and the stress warnings.
fn one(c: &Circuit, pf: &PlannedFault, opts: &FmeaOptions, defs: &[MeasureDef], nominal: &[Option<f64>], base_warnings: &BTreeSet<String>, nominal_smoke: &BTreeSet<String>) -> Outcome {
    let fault = match &pf.fault {
        Ok(f) => f,
        // the row does not fit the part (a pin or parameter it has not): unsupported, not a failed run
        Err(d) => return unsupported(d.to_string()),
    };
    let mut fc = match failure_modes::apply(c, fault) {
        Ok(fc) => fc,
        // the transform itself refuses (no value to drift, no ESR to raise): unsupported, not a failed run
        Err(d) => return unsupported(diag_text(&d)),
    };
    // a fault that leaves the circuit unloadable (a source crowbarred by its own short, a floating net) is a row
    // that could not be judged, not a silent drop
    if let Some(e) = first_error(&fc.diags) {
        return unjudged(defs, nominal, e);
    }
    let mut out = match tolerance::run_base(&fc, &opts.base) {
        Ok(out) => out,
        Err(d) => return unjudged(defs, nominal, first_error(&d).unwrap_or_else(|| "The faulted run failed.".into())),
    };
    // an unphysical result must not start a chain (its figures are not ratings anyone builds)
    if let Some(u) = new_stress_warnings(&fc, &out, base_warnings).iter().find(|d| d.code == codes::W_UNPHYSICAL) {
        return unjudged(defs, nominal, diag_text(u));
    }
    let mut cascade = Vec::new();
    let mut cascade_runs = 0usize;
    let mut cut = None;
    let mut cascade_note = None;
    if opts.max_depth > 0 {
        match cascade_not_checked(opts) {
            Some(note) => cascade_note = Some(note),
            None => {
                let chain = follow_damage(c, fc, out, &pf.part, nominal_smoke, opts, base_warnings);
                if chain.failure.is_some() {
                    return unjudged_chain(defs, nominal, chain);
                }
                fc = chain.circuit;
                out = chain.out;
                cascade = chain.steps;
                cascade_runs = chain.runs;
                cut = chain.cut;
            }
        }
    }
    // the measurements and the severity are judged on the last circuit of the chain
    let results = measure::eval_all(defs, &out.data());
    let measurements: Vec<FmeaMeasure> = results.iter().enumerate().map(|(i, r)| measure_row(&defs[i], nominal.get(i).copied().flatten(), r)).collect();
    let new_warnings = new_stress_warnings(&fc, &out, base_warnings);
    let mut warnings: Vec<String> = new_warnings.iter().map(warning_text).collect();
    let (mut severity, diagnostic) = e2_severity(&new_warnings, &measurements, opts.band);
    // destructive outranks the final circuit's own grade: the destruction happened even if the last circuit PASSes
    if severity != Some(4) && !cascade.is_empty() {
        severity = Some(3);
    }
    if let Some(next_part) = &cut {
        warnings.push(format!(
            "{W_CASCADE_DEPTH} {next_part} is still over its rating when the chain stopped at maxDepth {}; raise `maxDepth` to {}",
            opts.max_depth,
            opts.max_depth.saturating_add(1)
        ));
    }
    Outcome { measurements, severity, warnings, diagnostic, cascade, cascade_note, cascade_runs }
}

// ------------------------------------------------------------------------------------------------ the tool

/// The fault runner: nominal run first, then the ordered plan at most [`tolerance::MAX_JOBS`] at once.
///
/// Errors only for a bad request (an unknown mode, a plan over [`MAX_RUNS`] without `force`) or a nominal run that
/// fails; a transform that does not apply is an unsupported row, and a fault that cannot be solved is a severity-4
/// row, each with its diagnostic.
///
/// The runs belong to no [`crate::analysis::run_state`] owner (owner 0); [`run_owned`] is the same run under an owner.
pub fn run(c: &Circuit, opts: &FmeaOptions, defs: &[MeasureDef]) -> Result<FmeaReport, Vec<Diag>> {
    run_owned(c, opts, defs, 0)
}

/// [`run`] with a [`crate::analysis::run_state`] owner: the nominal analysis on the calling thread and every job of the
/// fault pool run inside [`crate::analysis::run_state::owned`], so [`crate::analysis::run_state::cancel_of`] stops this
/// call's runs and nothing else (the `fmea` tool's `timeout` watchdog uses that). `run` passes owner 0: no owner.
pub fn run_owned(c: &Circuit, opts: &FmeaOptions, defs: &[MeasureDef], owner: u64) -> Result<FmeaReport, Vec<Diag>> {
    crate::analysis::run_state::owned(owner, || run_inner(c, opts, defs, owner))
}

/// A measurement may name a probe by its label, as the app's measurements do ("V LDO"): the probe's own series then,
/// `V(net)` for a voltage probe and `I(part)` for a current probe. A name that is already a series is left as it is.
fn probe_signals(c: &Circuit, defs: &[MeasureDef]) -> Vec<MeasureDef> {
    let names = crate::analysis::series_names(c);
    let series = |s: &str| -> Option<String> {
        let w = s.trim();
        if w.is_empty() || names.iter().any(|n| n.eq_ignore_ascii_case(w)) {
            return None;
        }
        let p = c.file.probes.iter().find(|p| p.label.trim().eq_ignore_ascii_case(w))?;
        match p.kind.as_str() {
            "v" | "" => p.at.and_then(|at| c.net_at(at)).filter(|n| *n != 0).map(|n| format!("V({})", c.nets[n].name)),
            "i" => p.part.as_ref().map(|id| format!("I({id})")),
            _ => None,
        }
    };
    defs.iter()
        .map(|d| {
            let mut d = d.clone();
            if let Some(n) = series(&d.signal) {
                d.signal = n;
            }
            if let Some(n) = series(&d.signal2) {
                d.signal2 = n;
            }
            d
        })
        .collect()
}

fn run_inner(c: &Circuit, opts: &FmeaOptions, defs: &[MeasureDef], owner: u64) -> Result<FmeaReport, Vec<Diag>> {
    let defs = &probe_signals(c, defs);
    let (full_plan, resolved) = build_plan(c, opts)?;
    // a part's own overstress note is a request setting: a broken one is refused here, never silently replaced
    failure_modes::check_overstress_overrides(c)?;
    let planned = full_plan.len();
    // stage 3: the mission time is a number of hours from 0 up (0 is off); when it is on, the probability needs every
    // fault (a truncated plan has un-run modes, whose severities are unknown), something to judge the runs by, and at
    // least one part with failure data
    if !(opts.mission_hours.is_finite() && opts.mission_hours >= 0.0) {
        return Err(vec![Diag::error(
            codes::E_PARAM,
            format!("Mission time must be 0 or more hours. Got {}.", opts.mission_hours),
            "Use for example 87600 (10 years).",
        )]);
    }
    if opts.mission_hours > 0.0 {
        if opts.max_faults.is_some() {
            return Err(vec![Diag::error(
                codes::E_PARAM,
                "Mission-time probability needs every failure mode. Remove `maxFaults`.",
                "Run the full plan, or drop the mission time.",
            )]);
        }
        if defs.is_empty() {
            return Err(vec![Diag::error(
                codes::E_PARAM,
                "Mission-time probability needs a measurement. The circuit has none.",
                "Add a measurement with limits, or use a circuit with ratings.",
            )]);
        }
        if !resolved.iter().any(|p| !p.modes.is_empty()) {
            return Err(vec![Diag::error(
                codes::E_PARAM,
                "Mission-time probability needs a part with failure data. No part here has any.",
                "Add an \"fm\" list to a part, or use a kind the failure table covers.",
            )]);
        }
        // E4b: the mission temperature and the input bracket are request settings; a bad one is refused before the run
        if let Some(t) = opts.temperature {
            if !(t.is_finite() && t >= crate::temperature::RANGE.0 && t <= crate::temperature::RANGE.1) {
                return Err(vec![Diag::error(
                    codes::E_PARAM,
                    format!(
                        "Mission temperature must be {} to {} degrees Celsius. Got {t}.",
                        crate::temperature::RANGE.0, crate::temperature::RANGE.1
                    ),
                    "Use for example 25, 55 or 85.",
                )]);
            }
        }
        if !(opts.rate_spread.is_finite() && opts.rate_spread >= 1.0) {
            return Err(vec![Diag::error(
                codes::E_PARAM,
                format!("`rateSpread` must be a number from 1 up (1 is off), got {}.", opts.rate_spread),
                "Use 2 for a factor-of-two input bracket, or 1 to turn it off.",
            )]);
        }
        // E4b: the declared structure; the shape checks are the parser's too, so a directly built Structure cannot bypass
        // them, and the circuit-dependent checks (the part exists, is not a drawing aid, has data and a rate) live here
        if let Some(structure) = &opts.structure {
            check_structure(c, &resolved, structure)?;
        }
    }
    let mut plan = full_plan;
    if let Some(max) = opts.max_faults {
        plan.truncate(max);
    }
    // the run cap: one nominal run, one run per fault, and up to maxDepth cascade runs per fault (an upper bound)
    let stage_one = plan.len().saturating_add(1);
    let with_cascade = 1usize.saturating_add(plan.len().saturating_mul(opts.max_depth.saturating_add(1)));
    if !opts.force && with_cascade > MAX_RUNS {
        let message = if opts.max_depth == 0 {
            format!("The failure analysis would run {stage_one} analyses (1 nominal and {} faults), over the limit of {MAX_RUNS}.", plan.len())
        } else {
            format!(
                "The failure analysis would run {stage_one} analyses (1 nominal and {} faults), and up to {with_cascade} with the cascade (maxDepth {}), over the limit of {MAX_RUNS}.",
                plan.len(),
                opts.max_depth
            )
        };
        return Err(vec![Diag::error(
            codes::E_PARAM,
            message,
            "Lower the fault count (`maxFaults`), pick fewer modes, lower `maxDepth`, or pass `force` to run it anyway.",
        )]);
    }
    if let Some((ids, names)) = tolerance::left_out(c) {
        return Err(vec![Diag::error(codes::E_MODEL, format!("The failure estimate cannot run {names}: no live model."), "Assign a model that runs live, or take the part out.").with_parts(ids)]);
    }
    // the nominal run: the reference values, and the warning set a fault is compared against
    let started = if cfg!(target_arch = "wasm32") { None } else { Some(Instant::now()) };
    let base_out = tolerance::run_base(c, &opts.base).map_err(|d| {
        vec![Diag::error(codes::E_PARAM, format!("The nominal run failed, so there is nothing to compare: {}", first_error(&d).unwrap_or_else(|| "the analysis did not solve".into())), "Fix the circuit first (run the analysis once without a fault).")]
    })?;
    let nominal_measures = measure::eval_all(defs, &base_out.data());
    let nominal_values: Vec<Option<f64>> = nominal_measures.iter().map(|m| m.value).collect();
    let base_warnings: BTreeSet<String> = stress_warnings(c, &base_out).into_iter().filter(|d| relevant_warning(&d.code)).map(|d| warning_key(&d)).collect();
    // the parts already destroyed before any fault: they can never be a cascade candidate (stage 2)
    let nominal_smoke: BTreeSet<String> = if opts.max_depth > 0 && opts.cascade_refusal.is_none() && !matches!(opts.base, Base::Ac { .. }) {
        let (op, waves) = derate_input(&base_out);
        let (_, rows) = stress::derate(c, op, waves, CASCADE_LIMIT_PCT);
        rows.iter().filter(|r| fails(r, opts.fails_at)).map(|r| r.part.clone()).collect()
    } else {
        BTreeSet::new()
    };
    let nominal_sec = started.map(|t| t.elapsed().as_secs_f64()).unwrap_or(0.0);
    let nominal = RunResult { values: Vec::new(), measures: nominal_measures, out: None, error: None };

    // the pool and the cap of the tolerance runner, results in plan order; every job carries the call's owner into its
    // worker thread, so a timeout stops the fault runs too
    let jobs = threads::for_jobs(plan.len() + 1).min(tolerance::MAX_JOBS);
    let outcomes = threads::map_n_owned(owner, &plan, jobs, |pf| one(c, pf, opts, defs, &nominal_values, &base_warnings, &nominal_smoke));
    let cascade_runs: usize = outcomes.iter().map(|o| o.cascade_runs).sum();

    let rows: Vec<FmeaRow> = plan
        .iter()
        .zip(outcomes)
        .map(|(pf, o)| FmeaRow {
            part: pf.part.clone(),
            kind: pf.kind.clone(),
            mode: pf.mode.clone(),
            pins: pf.pins.clone(),
            share: pf.share,
            rate_fit: pf.rate_fit,
            source: pf.source.clone(),
            severity: o.severity,
            detected: None,
            measurements: o.measurements,
            warnings: o.warnings,
            diagnostic: o.diagnostic,
            cascade: o.cascade,
            cascade_note: o.cascade_note,
        })
        .collect();
    let summary = summarize(&rows);
    let parts_total = resolved.len();
    let no_failure_data: Vec<String> = resolved.iter().filter(|p| p.modes.is_empty()).map(|p| p.part.clone()).collect();
    let parts_with_data = parts_total - no_failure_data.len();
    let mut defaults: BTreeMap<String, usize> = BTreeMap::new();
    for pm in &resolved {
        *defaults.entry(pm.source.as_str().to_string()).or_default() += 1;
    }
    let no_rating = parts_without_ratings(c, &resolved);
    // stage 3: one report over the same rows (the full plan: `maxFaults` is refused with a mission time) and the real
    // part rates, never the rows' 1.0 ordering fallback
    let probability = if opts.mission_hours > 0.0 {
        Some(probability::from_rows_with(
            &rows,
            &resolved,
            &probability::ProbabilityOptions {
                mission_hours: opts.mission_hours,
                temperature: opts.temperature,
                rate_spread: opts.rate_spread,
                structure: opts.structure.clone(),
            },
        ))
    } else {
        None
    };
    Ok(FmeaReport {
        failed_runs: summary.failed_runs,
        unsupported: summary.unsupported,
        rows,
        nominal,
        faults_planned: planned,
        faults_run: plan.len(),
        parts_total,
        parts_with_data,
        no_failure_data,
        defaults,
        no_rating,
        summary,
        seed: opts.seed,
        max_depth: opts.max_depth,
        cascade_runs,
        probability,
        nominal_sec,
    })
}

/// The circuit-dependent checks of a declared reliability structure (E4b): the shape and k checks are
/// [`probability::Structure::validate`]'s; here every named part must be a part of the circuit, not a drawing aid, and
/// must have failure data and a known rate. Refused with `E_PARAM` and a fix, before any fault runs.
fn check_structure(c: &Circuit, resolved: &[PartModes], structure: &probability::Structure) -> Result<(), Vec<Diag>> {
    structure.validate().map_err(|d| vec![d])?;
    for group in &structure.groups {
        for name in &group.parts {
            let Some(part) = c.part(name) else {
                return Err(vec![Diag::error(
                    codes::E_PARAM,
                    format!("The reliability structure names {name}, which is not a part of the circuit."),
                    "Use a part id from the circuit, or remove it from the structure.",
                )]);
            };
            if failure_modes::is_drawing_part(&part.kind) {
                let what = if part.kind == "gnd" { "a ground symbol".to_string() } else { format!("a {} drawing aid", part.kind) };
                return Err(vec![Diag::error(
                    codes::E_PARAM,
                    format!("The reliability structure names {name}, {what}. Drawing aids are not parts and cannot fail."),
                    "Remove it from the structure.",
                )]);
            }
            let Some(pm) = resolved.iter().find(|p| p.part == *name) else {
                return Err(vec![Diag::error(
                    codes::E_PARAM,
                    format!("The reliability structure names {name}, which is not a part of the circuit."),
                    "Use a part id from the circuit, or remove it from the structure.",
                )]);
            };
            if pm.modes.is_empty() {
                return Err(vec![Diag::error(
                    codes::E_PARAM,
                    format!("The reliability structure names {name}, which has no failure data."),
                    format!("Give {name} an \"fm\" list and a fit, or remove it from the structure."),
                )]);
            }
            if pm.fit.is_none() {
                return Err(vec![Diag::error(
                    codes::E_PARAM,
                    format!("The reliability structure names {name}, which has no fit note."),
                    format!("Add a fit note (FIT) to {name}, or remove it from the structure."),
                )]);
            }
        }
    }
    Ok(())
}

/// Parts of the resolved set that carry no rating note at all (`stress::rating` reads the top-level fields only).
fn parts_without_ratings(c: &Circuit, resolved: &[PartModes]) -> Vec<String> {
    let mut out = Vec::new();
    for pm in resolved {
        let Some(i) = c.parts.iter().position(|p| p.id == pm.part) else { continue };
        if !RATING_KEYS.iter().any(|k| stress::rating(c, i, k).is_some()) {
            out.push(pm.part.clone());
        }
    }
    out
}

fn summarize(rows: &[FmeaRow]) -> FmeaSummary {
    let mut s = FmeaSummary::default();
    for r in rows {
        match r.severity {
            Some(0) => s.level_0 += 1,
            Some(1) => s.level_1 += 1,
            Some(2) => s.level_2 += 1,
            // destructive: the cascade destroyed at least one further part and the last circuit was judged
            Some(3) => s.level_3 += 1,
            None => s.unsupported += 1,
            // the only value left is 4: a run that was attempted and could not be judged
            Some(_) => {
                s.level_4 += 1;
                s.failed_runs += 1;
            }
        }
        s.not_judged += r.measurements.iter().filter(|m| m.pass.is_none()).count();
        s.warnings += r.warnings.len();
    }
    s
}

fn num(v: f64) -> Value {
    if v.is_finite() {
        json!(v)
    } else {
        Value::Null
    }
}

fn measure_json(m: &FmeaMeasure) -> Value {
    json!({
        "name": m.name, "kind": m.kind, "nominal": m.nominal, "value": m.value, "unit": m.unit,
        "min": m.min, "max": m.max, "pass": m.pass,
        "delta": m.delta, "deltaPct": m.delta_pct, "detector": m.detector,
    })
}

fn cascade_json(s: &CascadeStep) -> Value {
    json!({
        "step": s.step, "part": s.part, "kind": s.kind, "rating": s.rating,
        "value": num(s.value), "ratingValue": num(s.rating_value), "pct": num(s.pct), "mode": s.mode,
    })
}

fn row_json(r: &FmeaRow) -> Value {
    json!({
        "part": r.part, "kind": r.kind, "mode": r.mode, "pins": r.pins, "share": r.share,
        "rateFit": r.rate_fit, "source": r.source, "severity": r.severity, "detected": r.detected,
        "measurements": r.measurements.iter().map(measure_json).collect::<Vec<_>>(),
        "warnings": r.warnings, "diagnostic": r.diagnostic,
        "cascade": r.cascade.iter().map(cascade_json).collect::<Vec<_>>(), "cascadeNote": r.cascade_note,
    })
}

/// The tool JSON (the CLI and the MCP tool print it): the rows, the nominal measurements and the summary. It holds
/// no wall time and no thread count, so the same seed gives the same JSON on one or six threads (plan 3.6 E). The
/// `probability` block is added only when the call asked for a mission time (stage 3), so every E2/E3 result is
/// unchanged.
pub fn report_json(r: &FmeaReport) -> Value {
    let source = |k: &str| r.defaults.get(k).copied().unwrap_or(0);
    let mut out = json!({
        "seed": r.seed,
        "maxDepth": r.max_depth,
        "maxRuns": MAX_RUNS,
        "faultsPlanned": r.faults_planned,
        "faultsRun": r.faults_run,
        "cascadeRuns": r.cascade_runs,
        "failedRuns": r.failed_runs,
        "unsupported": r.unsupported,
        "partsTotal": r.parts_total,
        "partsWithData": r.parts_with_data,
        "noFailureData": r.no_failure_data,
        "defaults": {"parts": r.parts_total, "part": source("part"), "family": source("family"), "kind": source("kind"), "none": source("none")},
        "noRating": r.no_rating,
        "summary": {
            "severity": {"0": r.summary.level_0, "1": r.summary.level_1, "2": r.summary.level_2, "3": r.summary.level_3, "4": r.summary.level_4},
            "notJudged": r.summary.not_judged,
            "warnings": r.summary.warnings,
            "unsupported": r.summary.unsupported,
            "failedRuns": r.summary.failed_runs,
        },
        "nominal": r.nominal.measures,
        "rows": r.rows.iter().map(row_json).collect::<Vec<_>>(),
    });
    if let Some(p) = &r.probability {
        out["probability"] = p.json();
    }
    out
}

fn csv_field(v: &str) -> String {
    if v.contains(',') || v.contains('"') || v.contains('\n') || v.contains('\r') {
        format!("\"{}\"", v.replace('"', "\"\""))
    } else {
        v.to_string()
    }
}

fn csv_num(v: Option<f64>) -> String {
    match v {
        Some(x) if x.is_finite() => {
            let s = format!("{x:.10e}");
            s
        }
        _ => String::new(),
    }
}

/// The row's destroyed parts as the CSV's "part:mode" chain, e.g. "R2:open" or "R2:open;R3:open".
fn cascade_chain(r: &FmeaRow) -> String {
    r.cascade.iter().map(|s| format!("{}:{}", s.part, s.mode)).collect::<Vec<_>>().join(";")
}

/// The fraction of the mission a counted row adds: `1 - exp(-rateFit * share * AF * T * 1e-9)`, at the part's mission
/// temperature. Empty when there is no mission time, when the row is not counted (severity 0/1/4/unsupported), or when
/// the row's part has no known rate (the row's `rateFit` is then the 1.0 ordering fallback, and the part is missing from
/// the probability block).
fn row_p_fail(r: &FmeaReport, row: &FmeaRow) -> Option<f64> {
    let p = r.probability.as_ref()?;
    if !probability::is_counted(row.severity) {
        return None;
    }
    let part = p.parts.iter().find(|x| x.part == row.part)?;
    Some(probability::p_fail(row.rate_fit * row.share * part.acceleration_factor, p.mission_hours))
}

/// The part's Birnbaum importance and rank for the CSV, when the probability block has them: an entry of the part in
/// the sum. It is a part property, so a row that does not count (severity 0/1/4 or unsupported) still fills it; only its
/// `pFail` cell stays empty. `None` without a mission time or for a part left out of the sum.
fn row_importance(r: &FmeaReport, row: &FmeaRow) -> Option<(f64, usize)> {
    let p = r.probability.as_ref()?;
    p.importance.iter().find(|i| i.part == row.part).map(|i| (i.birnbaum, i.rank))
}

/// The rows as CSV, one line per fault and measurement (`csv: true` in the tool, `--csv` in the CLI). A refused
/// transform has one line with its diagnostic and no measurement. After the row's `part:mode` cascade chain come the
/// part's Birnbaum importance and its rank, and the last column is the row's `pFail`, the fraction of the mission the
/// counted row adds (empty without a mission time, when the row is not counted, or when its part has no known rate).
pub fn csv_report(r: &FmeaReport) -> String {
    let mut s = String::from("part,kind,mode,pins,rateFit,share,severity,detected,diagnostic,measurement,measurementKind,unit,nominal,value,min,max,pass,delta,deltaPct,cascade,birnbaum,importanceRank,pFail\n");
    for row in &r.rows {
        let chain = csv_field(&cascade_chain(row));
        // the probability column is written at full round-trip precision: it is a fraction a caller may feed back into
        // 100 x pFail, and the other numeric columns keep the CSV's fixed 10-digit shape
        let pfail = match row_p_fail(r, row) {
            Some(x) if x.is_finite() => format!("{x}"),
            _ => String::new(),
        };
        let (birnbaum, rank) = match row_importance(r, row) {
            Some((b, rank)) if b.is_finite() => (format!("{b}"), rank.to_string()),
            _ => (String::new(), String::new()),
        };
        let base = |m: Option<&FmeaMeasure>| {
            let (name, kind, unit) = m.map(|m| (m.name.as_str(), m.kind.as_str(), m.unit.as_str())).unwrap_or(("", "", ""));
            let (nominal, value, min, max) = m.map(|m| (m.nominal, m.value, m.min, m.max)).unwrap_or((None, None, None, None));
            let pass = m.and_then(|m| m.pass).map(|p| if p { "true" } else { "false" }).unwrap_or("");
            let (delta, pct) = m.map(|m| (m.delta, m.delta_pct)).unwrap_or((None, None));
            format!(
                "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}\n",
                csv_field(&row.part), csv_field(&row.kind), csv_field(&row.mode), csv_field(&row.pins.join("+")), row.rate_fit, row.share,
                row.severity.map(|s| s.to_string()).unwrap_or_default(),
                row.detected.map(|d| if d { "true" } else { "false" }).unwrap_or(""), csv_field(row.diagnostic.as_deref().unwrap_or("")),
                csv_field(name), csv_field(kind), csv_field(unit), csv_num(nominal), csv_num(value), csv_num(min), csv_num(max), pass, csv_num(delta), csv_num(pct), chain, birnbaum, rank, pfail
            )
        };
        if row.measurements.is_empty() {
            s.push_str(&base(None));
        }
        for m in &row.measurements {
            s.push_str(&base(Some(m)));
        }
    }
    s
}

/// The pre-run estimate: runs and seconds (the nominal run's measured time times the runs, spread over the pool).
/// The CLI's `estimate` prints this without running a fault. `runs` counts every planned fault plus up to `maxDepth`
/// cascade analyses each, an upper bound: the real count is lower whenever a chain stops before its depth.
pub fn estimate_json(r: &FmeaReport, max_parallel: usize) -> Value {
    let runs = 1usize.saturating_add(r.faults_planned.saturating_mul(r.max_depth.saturating_add(1)));
    let lanes = max_parallel.max(1) as f64;
    let total = r.nominal_sec * runs as f64 / lanes;
    json!({
        "parts": r.parts_total,
        "faults": r.faults_planned,
        "maxDepth": r.max_depth,
        "runs": runs,
        "cascadeUpperBound": true,
        "nominalRunSec": num(r.nominal_sec),
        "totalSec": num(total),
        "maxParallelRuns": max_parallel,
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

    const SEVERITY: &str = r#"{"bsc":1,"name":"sev","parts":[
        {"id":"V1","type":"vdc","pins":[[0,0],[0,10]],"p":{"v":10}},
        {"id":"R1","type":"res","pins":[[0,0],[10,0]],"p":{"r":1000}},
        {"id":"R2","type":"res","pins":[[10,0],[10,10]],"p":{"r":1000}},
        {"id":"R4","type":"res","pins":[[0,0],[0,10]],"p":{"r":10000}},
        {"id":"G","type":"gnd","pins":[[0,10]]}],
      "wires":[[10,10,0,10]],"labels":[{"name":"OUT","at":[10,0]}],"probes":[]}"#;

    /// A 1 V follower on +-5 V rails: the review's case (`U1` has no `vos`, so its drift row refuses).
    const FOLLOWER: &str = r#"{"bsc":1,"name":"follower","parts":[
        {"id":"V1","type":"vdc","pins":[[0,0],[0,20]],"p":{"v":1}},
        {"id":"VP","type":"vdc","pins":[[10,0],[10,20]],"p":{"v":5}},
        {"id":"VN","type":"vdc","pins":[[20,0],[20,20]],"p":{"v":-5}},
        {"id":"U1","type":"opamp","pins":[[0,0],[30,0],[30,10],[10,0],[20,0]]},
        {"id":"G","type":"gnd","pins":[[0,20]]}],
      "wires":[[10,20,0,20],[20,20,0,20],[30,10,30,0]],"labels":[{"name":"OUT","at":[30,10]}],"probes":[]}"#;

    /// Puts the process-wide thread setting back even when an assertion panics, so one failed test cannot change what
    /// the other tests in the same binary run with.
    struct ThreadsReset(Option<usize>);

    impl Drop for ThreadsReset {
        fn drop(&mut self) {
            threads::set(self.0);
        }
    }

    fn load(text: &str) -> Circuit {
        crate::load(text).unwrap_or_else(|d| panic!("{d:#?}"))
    }

    fn def(name: &str, signal: &str, min: Option<f64>, max: Option<f64>) -> MeasureDef {
        MeasureDef { name: name.into(), kind: "value".into(), signal: signal.into(), min, max, ..Default::default() }
    }

    fn run_divider(opts: FmeaOptions, defs: &[MeasureDef]) -> FmeaReport {
        run(&load(DIVIDER), &opts, defs).unwrap_or_else(|d| panic!("{d:#?}"))
    }

    /// Plan 3.6 E: the same seed gives byte-identical report JSON, on one thread or six.
    #[test]
    fn same_seed_same_json_on_one_or_six_threads() {
        let defs = vec![def("Vout", "V(OUT)", Some(4.9), Some(5.1))];
        let _reset = ThreadsReset(threads::setting());
        threads::set(Some(1));
        let one = run_divider(FmeaOptions::default(), &defs);
        threads::set(Some(6));
        let six = run_divider(FmeaOptions::default(), &defs);
        assert_eq!(one.seed, 1, "the default seed is 1 and is echoed");
        assert_eq!(report_json(&one), report_json(&six), "the report JSON must not depend on the thread count");
        assert_eq!(report_json(&one), report_json(&run_divider(FmeaOptions::default(), &defs)), "a repeat of the same seed differs");
    }

    /// The app's measurements name a probe by its label: "V MID" is the probe's net, not an unknown signal.
    #[test]
    fn a_probe_label_reads_the_probe_net() {
        let doc = DIVIDER.replace(r#""probes":[]"#, r#""probes":[{"label":"V MID","kind":"v","at":[10,0]}]"#);
        let rep = run(&load(&doc), &FmeaOptions::default(), &[def("V MID", "V MID", Some(4.9), Some(5.1))]).unwrap_or_else(|d| panic!("{d:#?}"));
        let m = &rep.nominal.measures[0];
        assert_eq!(m.pass, Some(true), "{m:?}");
        assert!((m.value.unwrap() - 5.0).abs() < 1e-9, "{m:?}");
    }

    /// Plan 3.6 F: the runner never writes into the circuit; its nominal run is a normal run.
    #[test]
    fn the_runner_does_not_change_the_circuit_or_a_normal_run() {
        let c = load(DIVIDER);
        let defs = vec![def("Vout", "V(OUT)", Some(4.9), Some(5.1))];
        let doc_before = serde_json::to_value(&c.file).unwrap();
        let before = crate::analysis::op(&c).unwrap();
        let direct = measure::eval_all(&defs, &measure::Data::Op(&before));
        let rep = run(&c, &FmeaOptions::default(), &defs).unwrap();
        let after = crate::analysis::op(&c).unwrap();
        assert_eq!(serde_json::to_value(&c.file).unwrap(), doc_before, "the fault runner wrote into the circuit document");
        assert_eq!(before.node_v, after.node_v, "a normal run after the FMEA differs from the one before it");
        assert_eq!(rep.nominal.measures, direct, "the nominal run is not a normal run");
    }

    /// The plan is ordered by rate x share, and `max_faults` keeps the likely faults: the two opens come first, then
    /// the two drifts, then the two shorts.
    #[test]
    fn the_plan_is_ordered_and_the_cap_keeps_the_likely_faults() {
        let defs = vec![def("Vout", "V(OUT)", Some(4.9), Some(5.1))];
        let opts = FmeaOptions { max_faults: Some(2), ..Default::default() };
        let rep = run_divider(opts, &defs);
        assert_eq!(rep.faults_planned, 6, "R1 and R2: open, drift and short");
        assert_eq!(rep.faults_run, 2);
        assert_eq!(rep.rows.iter().map(|r| (r.part.as_str(), r.mode.as_str())).collect::<Vec<_>>(), vec![("R1", "open"), ("R2", "open")]);
        let full = run_divider(FmeaOptions::default(), &defs);
        let modes: Vec<&str> = full.rows.iter().map(|r| r.mode.as_str()).collect();
        assert_eq!(modes, vec!["open", "open", "drift", "drift", "short", "short"], "rate x share order: 0.59, 0.36, 0.05");
        assert!(full.rows.iter().all(|r| r.share > 0.0 && r.rate_fit > 0.0 && !r.source.trim().is_empty()));
    }

    /// Plan 3.2's severity levels from the measured effect: 0 no movement, 1 outside the band but inside the limits,
    /// 2 a FAIL measurement, 4 a fault the circuit cannot be loaded with (E_VSRC_SHORT).
    #[test]
    fn severity_counts_the_measured_effect() {
        let c = load(SEVERITY);
        let defs = vec![def("Vout", "V(OUT)", Some(3.0), Some(6.0))];
        let rep = run(&c, &FmeaOptions::default(), &defs).unwrap();
        let row = |part: &str, mode: &str| rep.rows.iter().find(|r| r.part == part && r.mode == mode).unwrap_or_else(|| panic!("no {part} {mode}"));
        assert_eq!(rep.nominal.measures[0].value, Some(5.0));
        assert_eq!(row("R4", "open").severity, Some(0), "a part across the ideal source changes nothing");
        assert_eq!(row("R1", "drift").severity, Some(1), "4 V passes 3..6 V but moved -20 %");
        assert_eq!(row("R1", "open").severity, Some(2), "0 V fails 3..6 V");
        let four = row("R4", "short");
        assert_eq!(four.severity, Some(4), "shorting R4 crowbars the source");
        assert!(four.diagnostic.as_deref().is_some_and(|d| !d.is_empty()));
        assert_eq!((rep.failed_runs, rep.unsupported), (1, 0), "only the crowbar red run is a failure");
        for r in &rep.rows {
            assert!(matches!(r.severity, Some(0) | Some(1) | Some(2) | Some(4)), "level 3 is stage 2: {} {} -> {:?}", r.part, r.mode, r.severity);
            if r.severity != Some(4) {
                assert!(r.diagnostic.is_none() || r.severity == Some(4));
            }
        }
    }

    /// A transform that refuses its part becomes an unsupported row with the diagnostic, never a silent drop and never
    /// a failed run (plan 3.2 keeps level 4 for a run that could not be judged; survey 8.2 wants `summary.unsupported`).
    #[test]
    fn a_refused_transform_is_unsupported_with_the_diagnostic() {
        // a polarized capacitor has an esr_up row, but this one sets no esr, so the transform refuses it
        let rc = r#"{"bsc":1,"name":"rc","parts":[
            {"id":"V1","type":"vdc","pins":[[0,0],[0,10]],"p":{"v":1}},
            {"id":"R1","type":"res","pins":[[0,0],[10,0]],"p":{"r":1000}},
            {"id":"C1","type":"cap","variant":"polarized","pins":[[10,0],[10,10]],"p":{"c":1e-6}},
            {"id":"G","type":"gnd","pins":[[0,10]]}],
          "wires":[[10,10,0,10]],"labels":[{"name":"OUT","at":[10,0]}],"probes":[]}"#;
        let c = load(rc);
        let defs = vec![def("Vout", "V(OUT)", Some(0.9), Some(1.1))];
        let opts = FmeaOptions { modes: vec!["esr_up".into()], ..Default::default() };
        let rep = run(&c, &opts, &defs).unwrap();
        let refused = rep.rows.iter().find(|r| r.part == "C1" && r.mode == "esr_up").expect("the refused row");
        assert_eq!(refused.severity, None, "a refused transform is unsupported, not level 4");
        assert!(refused.diagnostic.as_deref().is_some_and(|d| d.contains("ESR")), "{:?}", refused.diagnostic);
        assert_eq!(refused.measurements, Vec::new(), "no measurement list for a transform that never ran");
        assert_eq!((rep.failed_runs, rep.unsupported), (0, 1), "unsupported is not a failed run");
        assert_eq!((rep.summary.level_4, rep.summary.unsupported), (0, 1));
        let j = report_json(&rep);
        assert_eq!((j["failedRuns"].as_u64(), j["unsupported"].as_u64()), (Some(0), Some(1)));
        assert_eq!((j["summary"]["severity"]["4"].as_u64(), j["summary"]["unsupported"].as_u64()), (Some(0), Some(1)));
        assert_eq!(j["rows"][0]["severity"], Value::Null, "an unsupported row has no severity: {j}");
        assert!(j["rows"][0]["diagnostic"].as_str().is_some_and(|d| d.contains("ESR")), "{j}");
    }

    /// The review's case: a generic opamp carries `vos`-drift as its only drift row, but it sets no `vos`, so that row
    /// cannot run. It is unsupported (not severity 4, not `failedRuns`) and still listed with its diagnostic.
    #[test]
    fn a_missing_drift_value_is_unsupported_not_a_failed_run() {
        let c = load(FOLLOWER);
        let defs = vec![def("Vout", "V(OUT)", Some(0.5), Some(2.0))];
        let opts = FmeaOptions { modes: vec!["drift".into()], ..Default::default() };
        let rep = run(&c, &opts, &defs).unwrap();
        assert_eq!((rep.faults_planned, rep.faults_run), (1, 1), "U1's one drift row is attempted and listed");
        let row = rep.rows.iter().find(|r| r.part == "U1").expect("the U1 drift row");
        assert_eq!(row.mode, "drift");
        assert_eq!(row.severity, None);
        assert!(row.diagnostic.as_deref().is_some_and(|d| d.contains("vos")), "{:?}", row.diagnostic);
        assert_eq!(row.measurements, Vec::new());
        assert_eq!((rep.failed_runs, rep.unsupported), (0, 1));
        assert_eq!((rep.summary.level_0, rep.summary.level_1, rep.summary.level_2, rep.summary.level_4, rep.summary.unsupported), (0, 0, 0, 0, 1));
        let j = report_json(&rep);
        assert_eq!((j["failedRuns"].as_u64(), j["unsupported"].as_u64()), (Some(0), Some(1)));
        assert_eq!(j["summary"]["unsupported"].as_u64(), Some(1));
        assert_eq!(j["rows"][0]["severity"], Value::Null);
        assert!(j["rows"][0]["diagnostic"].as_str().is_some_and(|d| d.contains("vos")), "{j}");
    }

    /// A plan over MAX_RUNS is refused without `force`, and the request names the count.
    #[test]
    fn a_plan_over_the_limit_is_refused_unless_forced() {
        // 700 resistors in series across a 1 V source, three modes each: 2100 faults over the 2000-run limit.
        let mut parts = vec![r#"{"id":"V1","type":"vdc","pins":[[0,0],[0,10]],"p":{"v":1}}"#.to_string(), r#"{"id":"G","type":"gnd","pins":[[0,10]]}"#.to_string()];
        for k in 0..700 {
            let (a, b) = (k, k + 1);
            parts.push(format!(r#"{{"id":"R{k}","type":"res","pins":[[{a},0],[{b},0]],"p":{{"r":1000}}}}"#));
        }
        let doc = format!(r#"{{"bsc":1,"name":"many","parts":[{}],"wires":[[700,0,0,10]],"labels":[],"probes":[]}}"#, parts.join(","));
        let c = crate::parse(&doc).unwrap_or_else(|d| panic!("{d:#?}"));
        assert!(failure_modes::resolve(&c).len() >= 700);
        let e = run(&c, &FmeaOptions::default(), &[]).unwrap_err();
        assert!(e[0].message.contains("over the limit"), "{}", e[0].message);
        assert!(e[0].message.contains("2101"), "the count is named: {}", e[0].message);
        // with the cap the plan is inside the limit and runs the first rows
        let capped = run(&c, &FmeaOptions { max_faults: Some(5), ..Default::default() }, &[]).unwrap();
        assert_eq!(capped.faults_planned, 2100);
        assert_eq!(capped.faults_run, 5);
    }

    /// The rated divider of `tests/fixtures/failure/cascade_divider.bsc`: 10 V, R1 = R2 = 1 k, both `prated` 0.05 W.
    const RATED_DIVIDER: &str = r#"{"bsc":1,"name":"rated-div","parts":[
        {"id":"V1","type":"vdc","pins":[[0,0],[0,10]],"p":{"v":10}},
        {"id":"R1","type":"res","pins":[[0,0],[10,0]],"p":{"r":1000},"prated":0.05},
        {"id":"R2","type":"res","pins":[[10,0],[10,10]],"p":{"r":1000},"prated":0.05},
        {"id":"G","type":"gnd","pins":[[0,10]]}],
      "wires":[[10,10,0,10]],"labels":[{"name":"OUT","at":[10,0]}],"probes":[]}"#;

    /// The reported JSON and the CSV carry the cascade: the step, the camelCase `ratingValue`, the summary's `"3"`,
    /// `maxDepth`, the `part:mode` CSV column, and `maxDepth` 0 runs stage 1 with no cascade and no extra analysis.
    #[test]
    fn the_cascade_is_in_the_json_and_the_csv() {
        let c = load(RATED_DIVIDER);
        let defs = vec![def("V(OUT)", "V(OUT)", Some(3.0), Some(7.0)), def("I(V1)", "I(V1)", None, None)];
        let opts = FmeaOptions { modes: vec!["short".into()], ..Default::default() };
        let rep = run(&c, &opts, &defs).unwrap_or_else(|d| panic!("{d:#?}"));
        let r1 = rep.rows.iter().find(|r| r.part == "R1" && r.mode == "short").unwrap_or_else(|| panic!("no R1 short row"));
        assert_eq!(r1.severity, Some(3), "R1 short destroys R2");
        assert_eq!(r1.cascade.len(), 1);
        let s = &r1.cascade[0];
        assert_eq!((s.step, s.part.as_str(), s.kind.as_str(), s.rating.as_str(), s.mode.as_str()), (1, "R2", "res", "prated", "open"));
        assert!((s.value - 0.1).abs() < 1e-9 && (s.rating_value - 0.05).abs() < 1e-12 && (s.pct - 200.0).abs() < 1e-9, "{s:#?}");
        assert_eq!((rep.max_depth, rep.cascade_runs), (DEFAULT_MAX_DEPTH, 2), "R1 short and R2 short each ran one cascade step");
        assert_eq!(rep.summary.level_3, 2);
        let j = report_json(&rep);
        assert_eq!(j["summary"]["severity"]["3"].as_u64(), Some(2), "{j}");
        assert_eq!((j["maxDepth"].as_u64(), j["cascadeRuns"].as_u64()), (Some(3), Some(2)), "{j}");
        let jr = j["rows"].as_array().and_then(|rows| rows.iter().find(|r| r["part"] == "R1" && r["mode"] == "short")).unwrap_or_else(|| panic!("no R1 short row in {j}"));
        assert_eq!(jr["cascade"][0]["ratingValue"].as_f64(), Some(0.05), "{jr}");
        assert_eq!(jr["cascade"][0]["mode"].as_str(), Some("open"));
        assert_eq!(jr["cascadeNote"], Value::Null, "a checked cascade has no note: {jr}");
        let csv = csv_report(&rep);
        let header = csv.lines().next().unwrap_or_default();
        assert!(header.ends_with(",pFail"), "the CSV's last column is the mission probability, after the cascade: {header}");
        assert!(header.contains(",cascade,"), "the cascade column moved one to the left: {header}");
        assert!(csv.contains("R2:open"), "the CSV carries the part:mode chain: {csv}");
        // maxDepth 0 is stage 1: R1 short is E2's severity 2 (10 V leaves 3..7 V), no cascade, no cascade analysis
        let stage1 = run(&c, &FmeaOptions { max_depth: 0, ..opts }, &defs).unwrap_or_else(|d| panic!("{d:#?}"));
        let s1 = stage1.rows.iter().find(|r| r.part == "R1" && r.mode == "short").unwrap_or_else(|| panic!("no R1 short row"));
        assert_eq!(s1.severity, Some(2));
        assert!(s1.cascade.is_empty());
        assert_eq!(stage1.cascade_runs, 0);
    }

    /// `fails_at` moves the point a part fails in a cascade: R1 short puts 0.1 W on a 0.12 W R2 (83 %), no cascade at the
    /// default 1, R2 opens at 0.8.
    #[test]
    fn fails_at_counts_a_part_as_failed_below_its_rating() {
        let c = load(&RATED_DIVIDER.replace(r#""p":{"r":1000},"prated":0.05},
        {"id":"G""#, r#""p":{"r":1000},"prated":0.12},
        {"id":"G""#));
        let defs = vec![def("V(OUT)", "V(OUT)", Some(3.0), Some(7.0))];
        let opts = FmeaOptions { modes: vec!["short".into()], ..Default::default() };
        let r1 = |o: &FmeaOptions| run(&c, o, &defs).unwrap_or_else(|d| panic!("{d:#?}")).rows.into_iter().find(|r| r.part == "R1" && r.mode == "short").unwrap_or_else(|| panic!("no R1 short row"));
        assert!(r1(&opts).cascade.is_empty(), "83 % of the rating is no failure at the default");
        let at = r1(&FmeaOptions { fails_at: 0.8, ..opts });
        assert_eq!(at.cascade.iter().map(|s| (s.part.as_str(), s.mode.as_str())).collect::<Vec<_>>(), vec![("R2", "open")]);
    }

    /// The run cap and the pre-run estimate count the cascade's upper bound `1 + faults * (1 + maxDepth)`; a depth that
    /// keeps the bound under 2000 still runs, one over it is refused with E2's stage-1 count in the message.
    #[test]
    fn the_cap_and_the_estimate_count_the_cascade_upper_bound() {
        let c = load(DIVIDER);
        let too_deep = FmeaOptions { max_depth: 500, ..Default::default() };
        let e = run(&c, &too_deep, &[]).expect_err("the cascade upper bound must count into the run cap");
        assert!(e[0].message.contains("1 nominal and 6 faults"), "{}", e[0].message);
        assert!(e[0].message.contains("with the cascade") && e[0].message.contains("maxDepth 500"), "{}", e[0].message);
        // 1 + 6 * (1 + 332) = 1999, just under the cap of 2000
        let ok = FmeaOptions { max_depth: 332, ..Default::default() };
        let rep = run(&c, &ok, &[]).unwrap_or_else(|d| panic!("{d:#?}"));
        assert_eq!((rep.faults_run, rep.cascade_runs), (6, 0), "an unrated circuit never cascades");
        let est = estimate_json(&rep, 6);
        assert_eq!(est["runs"].as_u64(), Some(1999), "{est}");
        assert_eq!((est["maxDepth"].as_u64(), est["cascadeUpperBound"].as_bool()), (Some(332), Some(true)), "{est}");
        // 1 + 6 * (1 + 333) = 2005, over the cap
        assert!(run(&c, &FmeaOptions { max_depth: 333, ..Default::default() }, &[]).is_err());
    }

    /// W137's `tests/it/cascade.rs` line 501 expects the `R0 open` row of `cascade_nominal_smoke.bsc` to be severity 0
    /// ("removing a part that was already over its rating changes no measurement"). That is wrong: the test measures
    /// `I(V1)` too, the divider draws 5 mA and R0 1 mA at nominal, and opening R0 leaves 5 mA, a 16.7 % move against the
    /// 1 % band, so E2's own severity 1 rule makes the row 1. The cascade half of that test (R0 is never destroyed)
    /// holds; the engine follows E2's rule, which stage 2 must not change.
    #[test]
    fn removing_the_nominal_smoke_part_moves_the_source_current() {
        let c = load(
            r#"{"bsc":1,"name":"nominal-smoke","parts":[
                {"id":"V1","type":"vdc","pins":[[0,0],[0,8]],"p":{"v":10}},
                {"id":"R1","type":"res","pins":[[4,0],[4,4]],"p":{"r":1000},"prated":0.05},
                {"id":"R2","type":"res","pins":[[8,4],[8,8]],"p":{"r":1000},"prated":0.05},
                {"id":"R0","type":"res","pins":[[12,0],[12,8]],"p":{"r":10000},"prated":0.005},
                {"id":"G","type":"gnd","pins":[[16,8]]}],
              "wires":[],"labels":[{"name":"IN","at":[0,0]},{"name":"IN","at":[4,0]},{"name":"IN","at":[12,0]},
                {"name":"OUT","at":[4,4]},{"name":"OUT","at":[8,4]},{"name":"0","at":[0,8]},{"name":"0","at":[8,8]},
                {"name":"0","at":[12,8]},{"name":"0","at":[16,8]}],"probes":[]}"#,
        );
        let defs = vec![def("V(OUT)", "V(OUT)", Some(4.9), Some(5.1)), def("I(V1)", "I(V1)", None, None)];
        let rep = run(&c, &FmeaOptions { modes: vec!["open".into(), "short".into()], ..Default::default() }, &defs).unwrap_or_else(|d| panic!("{d:#?}"));
        let nominal_i = rep.nominal.measures[1].value.unwrap_or_else(|| panic!("no nominal I(V1)"));
        assert!((nominal_i + 6e-3).abs() < 1e-9, "nominal source current: 5 mA divider + 1 mA R0 = -6 mA, got {nominal_i}");
        let open = rep.rows.iter().find(|r| r.part == "R0" && r.mode == "open").unwrap_or_else(|| panic!("no R0 open row"));
        let opened_i = open.measurements[1].value.unwrap_or_else(|| panic!("no faulted I(V1)"));
        assert!((opened_i + 5e-3).abs() < 1e-9, "R0 open: the divider's -5 mA, got {opened_i}");
        let pct = open.measurements[1].delta_pct.unwrap_or_else(|| panic!("no delta_pct on I(V1)"));
        assert!((pct + 16.666666666666664).abs() < 1e-9, "(-5 mA - -6 mA) / -6 mA = -16.67 %, got {pct}");
        assert_eq!(open.severity, Some(1), "a 16.7 % move is E2's degraded level, not 0");
        assert!(open.cascade.is_empty(), "R0 was already destroyed at nominal and is not destroyed by its own removal");
    }

    /// A part's own `"overstress"` note is a request setting: a broken one refuses the whole call with the part named,
    /// the same way E2 refuses a broken `fm` list instead of silently using the kind's modes.
    #[test]
    fn a_broken_overstress_note_refuses_the_request() {
        let mut c = load(RATED_DIVIDER);
        if let Some(fp) = c.file.parts.iter_mut().find(|p| p.id == "R1") {
            fp.extra.insert("overstress".into(), json!({"prated": {"mode": "explode"}}));
        }
        let e = run(&c, &FmeaOptions::default(), &[]).expect_err("a broken overstress note must refuse the run");
        assert_eq!(e[0].code, codes::E_PARAM);
        assert!(e[0].parts.iter().any(|p| p == "R1") && e[0].message.contains("R1"), "{e:#?}");
    }

    /// The stage-3 fixture: the E2 divider with two parts of exactly 1000 FIT and one open mode each. R1 open gives 0 V
    /// and R2 open gives 10 V against 4.9..5.1 V, so both rows are severity 2 and the 1,000 FIT rates become the
    /// probability.
    const MISSION_DIVIDER: &str = r#"{"bsc":1,"name":"mission",
      "parts":[
        {"id":"V1","type":"vdc","pins":[[0,0],[0,10]],"p":{"v":10}},
        {"id":"R1","type":"res","pins":[[0,0],[10,0]],"p":{"r":1000},"fit":1000,
         "fm":[{"mode":"open","share":1.0,"source":"test"}]},
        {"id":"R2","type":"res","pins":[[10,0],[10,10]],"p":{"r":1000},"fit":1000,
         "fm":[{"mode":"open","share":1.0,"source":"test"}]},
        {"id":"G","type":"gnd","pins":[[0,10]]}],
      "wires":[[10,10,0,10]],"labels":[{"name":"OUT","at":[10,0]}],"probes":[]}"#;

    /// The mission-time block in the JSON and the `pFail` CSV column: 2 x 1000 FIT over 100,000 h is 1 - e^(-0.2) =
    /// 18.1269246922 % for the system and 9.5162581964 % per part; the row cell is its share of the same exponential.
    #[test]
    fn the_probability_is_in_the_json_and_the_csv() {
        let c = load(MISSION_DIVIDER);
        let defs = vec![def("Vout", "V(OUT)", Some(4.9), Some(5.1))];
        let opts = FmeaOptions { mission_hours: 1e5, modes: vec!["open".into()], ..Default::default() };
        let rep = run(&c, &opts, &defs).unwrap_or_else(|d| panic!("{d:#?}"));
        let p = rep.probability.as_ref().unwrap_or_else(|| panic!("no probability"));
        assert_eq!(p.mission_hours, 1e5);
        assert_eq!(p.parts.iter().map(|x| x.part.as_str()).collect::<Vec<_>>(), vec!["R1", "R2"], "circuit order");
        assert!(p.parts.iter().all(|x| x.lambda_fit == 1000.0 && x.kind == "res"));
        assert_eq!((p.lambda_fit, p.counted.rows, p.counted.level_2, p.counted.level_3), (2000.0, 2, 2, 0));
        assert!((p.p_fail - 0.18126924692201818).abs() < 1e-15, "the system figure: {}", p.p_fail);
        assert!((p.parts[0].p_fail - 0.09516258196404048).abs() < 1e-15);
        let j = report_json(&rep);
        let block = &j["probability"];
        assert_eq!(block["missionHours"].as_f64(), Some(1e5));
        assert_eq!(block["lambdaFit"].as_f64(), Some(2000.0));
        assert_eq!(block["system"]["parts"].as_u64(), Some(2));
        assert_eq!(block["system"]["lambdaFit"].as_f64(), Some(2000.0));
        assert_eq!(block["system"]["pFail"].as_f64(), block["pFail"].as_f64());
        assert_eq!(block["part"].as_array().map(|a| a.len()), Some(2));
        assert_eq!(block["part"][0]["part"].as_str(), Some("R1"));
        assert_eq!(block["part"][0]["kind"].as_str(), Some("res"));
        assert_eq!(block["part"][0]["lambdaFit"].as_f64(), Some(1000.0));
        assert!((block["part"][0]["pFail"].as_f64().unwrap_or(f64::NAN) - 0.09516258196404048).abs() < 1e-15);
        assert!(block["noRate"].as_array().is_some_and(|a| a.is_empty()));
        let csv = csv_report(&rep);
        let header = csv.lines().next().unwrap_or_default();
        assert!(header.ends_with(",pFail"), "{header}");
        let r1 = csv.lines().find(|l| l.starts_with("R1,res,open,")).unwrap_or_else(|| panic!("no R1 open line: {csv}"));
        let cell = r1.split(',').next_back().unwrap_or_default();
        let got: f64 = cell.parse().unwrap_or_else(|e| panic!("pFail cell {cell:?}: {e}"));
        assert!((got - 0.09516258196404048).abs() < 1e-12, "the row's fraction of the mission (10 digits in the CSV): {got}");
    }

    /// Without a mission time the result and the JSON are E2's: no block, no mission figure. The CSV keeps the column
    /// (a stable shape) with an empty cell; the rows still carry their severity 2.
    #[test]
    fn no_mission_time_no_probability_block() {
        let c = load(MISSION_DIVIDER);
        let defs = vec![def("Vout", "V(OUT)", Some(4.9), Some(5.1))];
        let rep = run(&c, &FmeaOptions { modes: vec!["open".into()], ..Default::default() }, &defs).unwrap_or_else(|d| panic!("{d:#?}"));
        assert!(rep.probability.is_none());
        let j = report_json(&rep);
        assert!(j.get("probability").is_none(), "no mission time, no block: {j}");
        assert!(rep.rows.iter().all(|r| r.severity == Some(2)), "the rows are still failures; only the mission time is missing");
        let csv = csv_report(&rep);
        assert!(csv.lines().next().unwrap_or_default().ends_with(",pFail"));
        for line in csv.lines().skip(1) {
            assert_eq!(line.split(',').next_back(), Some(""), "an empty pFail cell without a mission time: {line}");
        }
    }

    /// The refusals: a mission time needs the full plan (no `maxFaults`), a measurement and a part with failure data; a
    /// bad mission time is refused; 0 is off and refuses nothing.
    #[test]
    fn a_mission_time_needs_the_full_plan_a_measurement_and_data() {
        let c = load(MISSION_DIVIDER);
        let defs = vec![def("Vout", "V(OUT)", Some(4.9), Some(5.1))];
        let e = run(&c, &FmeaOptions { mission_hours: 1e5, max_faults: Some(1), ..Default::default() }, &defs).expect_err("a truncated plan has un-run modes");
        assert_eq!(e[0].code, codes::E_PARAM);
        assert!(e[0].message.contains("maxFaults") && e[0].message.contains("every failure mode"), "{}", e[0].message);
        let e = run(&c, &FmeaOptions { mission_hours: 1e5, ..Default::default() }, &[]).expect_err("nothing to judge by");
        assert!(e[0].message.contains("measurement"), "{}", e[0].message);
        for bad in [f64::NAN, -1.0, f64::INFINITY] {
            let e = run(&c, &FmeaOptions { mission_hours: bad, ..Default::default() }, &defs).expect_err("a bad mission time");
            assert!(e[0].message.contains("Mission time"), "{bad}: {}", e[0].message);
        }
        let nodata = load(
            r#"{"bsc":1,"name":"nodata","parts":[
                {"id":"V1","type":"vdc","pins":[[0,0],[0,10]],"p":{"v":1}},
                {"id":"G","type":"gnd","pins":[[0,10]]}],
              "wires":[],"labels":[{"name":"IN","at":[0,0]}],"probes":[]}"#,
        );
        let defs = vec![def("Vin", "V(IN)", Some(0.9), Some(1.1))];
        let e = run(&nodata, &FmeaOptions { mission_hours: 1e5, ..Default::default() }, &defs).expect_err("no part with failure data");
        assert!(e[0].message.contains("failure data"), "{}", e[0].message);
        // 0 is off: no block, no refusal, even on a circuit with no data
        let off = run(&nodata, &FmeaOptions { mission_hours: 0.0, ..Default::default() }, &defs).unwrap_or_else(|d| panic!("{d:#?}"));
        assert!(off.probability.is_none());
        assert_eq!(off.rows.len(), 0);
    }
}
