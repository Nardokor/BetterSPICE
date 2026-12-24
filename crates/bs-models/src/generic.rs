//! `bspice models generic`: one automatic run over the catalog (docs/MODELS.md).
//!
//! Every catalog entry goes through the live-view templates in order: the device-class params benches
//! (`validate::Worker`), the two-terminal equivalents (`equiv.rs`), then the multi-pin families
//! (`equiv_multi::families`), plus the model families (`.model` cards / accurate-only fits, `Family::serves_models`).
//! Per model the driver measures the vendor model, fits, measures the error and tries the next template when the fit
//! is over its limit; the best candidate is kept and flagged (`over_limit`). A crash, hang or job no worker took is
//! retried with longer limits and the repair rules (converted text only, coarse convergence options, N-port fallback).
//! When the retry ladder is used up without a live record, the families that never had their turn still run alone on a
//! fresh worker (`family_only_repair`): a dead params worker cannot take the multi-pin family stage with it.
//!
//! The run writes one line per model as it finishes (`<out>/records.jsonl`), so `--resume` continues after a kill
//! and reruns only new or changed ids: every record carries the content hash of the model's file and catalog entry.
//! New work is not started while the machine has less than 6 GB free RAM (`--min-free-gb`).
//!
//! Output: `<out>/records.jsonl` (one record per line, appended as models finish), `<out>/records.json` (all records
//! by id) and `<out>/_stats.json`. The worker program is `bspice models generic-worker` (one model per stdin line).

use crate::catalog::{default_search_dirs, Catalog, Entry};
use crate::equiv::{self, EquivJob, EquivOut, EquivWorker};
use crate::ic::discrete::Figures;
use crate::ng::Mode;
use crate::pool;
use crate::validate::{Job, Worker};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Bump when a bench, a fit or the class rules change a record: `--resume` then reruns every model.
pub const GENERIC_VERSION: u32 = 1;
/// Free memory below which the run starts no new job.
pub const MIN_FREE_RAM_GB: f64 = 6.0;
/// Default per-bench ngspice timeout (seconds); `--timeout` overrides it.
pub const DEFAULT_TIMEOUT: u64 = 20;
/// Attempts per model: the first run, the same run with twice the time, and two repairs (`driver_repair`,
/// `next_repair`) with four times the time; an op-amp or comparator goes to its repairs at once ([`max_attempts`]). A
/// `.model` card gets two more for the model families alone (`model_only_repair`), a subcircuit with a family stage gets
/// up to two for the families alone (`family_only_repair`).
pub const MAX_ATTEMPTS: u32 = 4;
/// Tries of a job no worker takes. They say nothing about the model and use up none of its attempts.
pub const MAX_NO_RUN: u32 = 3;

// -------------------------------------------------------------------------------------------------- records

/// One model to measure (the driver -> worker line).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct GenericJob {
    pub id: String,
    pub mpn: String,
    pub kind: String,
    /// Catalog `type`: `subckt` or `model:D`.
    #[serde(rename = "type", default)]
    pub ty: String,
    pub path: PathBuf,
    pub line: usize,
    #[serde(default)]
    pub pins: Vec<String>,
    #[serde(default)]
    pub hash: String,
    /// The catalog marks the vendor file encrypted: it is never opened or run; only a datasheet family may fit it.
    #[serde(default)]
    pub encrypted: bool,
    /// 0 for the first attempt a worker takes, then 1, 2, ... for the retries.
    #[serde(default)]
    pub attempt: u32,
    /// Repair rule of this attempt: "" none, "converted" (converted text only), "relax" (coarse convergence options),
    /// "pins" (no converter, half bridge or regulator circuit),
    /// "nport" (generic N-port fallback only), "blocks" / "blocks-converted" (every multi-pin family but the network, on
    /// the raw and then the converted text), "family" / "family-converted" (the families alone on a fresh worker,
    /// the params stage skipped: the retry ladder was used up without a live record).
    #[serde(default)]
    pub repair: String,
    /// Per-bench ngspice timeout for this attempt (seconds).
    #[serde(default = "default_timeout")]
    pub timeout: u64,
    /// Seconds this attempt has in all before the driver kills the worker, 0 when nothing does.
    #[serde(default)]
    pub limit: u64,
    /// Families left out of the multi-pin stage on a retry: a family whose own bench left ngspice dead is skipped
    /// so the families after it (the vendor's own network) can fit on a healthy engine. `clamp` is the clamp bench of the
    /// two-terminal stage.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skip_families: Vec<String>,
    /// The vendor figures an earlier attempt read, when its fit missed one: a family's device is judged on them too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub figures: Option<Figures>,
}

fn default_timeout() -> u64 {
    DEFAULT_TIMEOUT
}

/// One template tried on a model, as recorded in [`GenericOut::attempts`].
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Attempt {
    /// params | equiv | family | accurate | nport | worker
    pub stage: String,
    #[serde(default)]
    pub family: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub err: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<f64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub over_limit: bool,
    #[serde(default)]
    pub why: String,
}

/// Result for one model (the worker -> driver line, and one record in the store).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct GenericOut {
    pub id: String,
    pub mpn: String,
    pub kind: String,
    #[serde(rename = "type", default)]
    pub ty: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pins: Vec<String>,
    /// Live class: exact | approx | equivalent | functional | placeholder | none | encrypted | accurate-only.
    /// Empty while an attempt still asks for a retry.
    #[serde(default)]
    pub class: String,
    /// Family of the kept record: params | cap/ind/res/mov/diode | network/mos/igbt/logic/... | nport | accurate | none.
    #[serde(default)]
    pub family: String,
    /// Error of the kept fit or candidate; limit it was kept within (None when the template has no single limit).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub err: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<f64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub over_limit: bool,
    /// The live record is a stand-in built from datasheet values for an encrypted model (the vendor file was never
    /// opened): the model counts as live; `encrypted` is kept for encrypted models without a stand-in.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub built_from_datasheet: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    /// The engine record the live view runs: the kept fit, or the best over-limit candidate (`over_limit` set).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equiv: Option<Value>,
    /// The model-params record when the params stage fitted the model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
    /// The generic loading record when a placeholder ran (the live view's fallback).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nport: Option<Value>,
    /// Short sentence for the live view (at most 240 characters).
    #[serde(default)]
    pub how: String,
    /// The full text of a datasheet-built record (rows, limits, residuals, pin maps); the live view does not show it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
    /// Why there is no live record, or what was over the limit.
    #[serde(default)]
    pub reason: String,
    /// Content hash of the model's file and catalog entry this record was made from (`--resume`).
    #[serde(default)]
    pub hash: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attempts: Vec<Attempt>,
    #[serde(default)]
    pub retries: u32,
    #[serde(default)]
    pub ms: u64,
    /// Processor time the workers spent on this model, every attempt together (seconds, Windows only). A busy PC does not
    /// lengthen it, so a model that ran into a time limit can be told from a slow one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_s: Option<f64>,
    /// No worker took the job: the record says nothing about the model and `--resume` runs it again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_verdict: bool,
    /// The worker is dead after this attempt; the driver starts a fresh one for the retry.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dead: bool,
    /// Set by the worker when this attempt must be retried: the repair rule for the next attempt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry: Option<String>,
    /// A family the next attempt leaves out of the multi-pin stage (it left ngspice dead in this one).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_skip: Option<String>,
    /// The vendor figures a fit of this attempt missed, for the next attempt ([`GenericJob::figures`]). Not kept in a record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub figures: Option<Figures>,
    #[serde(default)]
    pub version: u32,
}

impl GenericOut {
    pub fn base(job: &GenericJob) -> GenericOut {
        GenericOut {
            id: job.id.clone(),
            mpn: job.mpn.clone(),
            kind: job.kind.clone(),
            ty: job.ty.clone(),
            pins: job.pins.clone(),
            hash: job.hash.clone(),
            version: GENERIC_VERSION,
            ..Default::default()
        }
    }
    /// True when this record is a final verdict on the model.
    pub fn final_verdict(&self) -> bool {
        !self.class.is_empty() && self.retry.is_none() && !self.no_verdict
    }
}

/// Live class of an engine equivalent record (or a model-equiv record holding one): the coverage report's
/// `live_cover::class_of` rule. Truth-table, sequential and timer blocks are `functional`, a structural / electrical
/// equivalent is `equivalent`, a plain loading N-port is `placeholder`, a table / function N-port is `functional`.
pub fn class_of_equiv(equiv: &Value) -> &'static str {
    crate::live_cover::class_of(false, None, Some(equiv), false).as_str()
}

// -------------------------------------------------------------------------------------------------- worker

/// A stage fit for one model: the engine record, its error and its limit.
#[derive(Clone, Debug, Default)]
struct StageFit {
    class: String,
    family: String,
    err: Option<f64>,
    limit: Option<f64>,
    over_limit: bool,
    built_from_datasheet: bool,
    max: Option<f64>,
    how: String,
    detail: String,
    equiv: Option<Value>,
    params: Option<Value>,
}

enum StageRes {
    Fit(StageFit),
    /// No fit from this stage; the sentence says why.
    None(String),
    /// ngspice died, hung or the raw text killed it: retry with this repair rule and a longer limit.
    Retry(String, String),
    Encrypted,
    /// Params: the live view has no direct map (accurate-only); the model families may fit the curves.
    AccurateOnly(String),
}

/// What the multi-pin family stage gave: the fit within its limit, its over-limit candidates, the N-port fallback.
#[derive(Default)]
struct MultiStage {
    chosen: Option<StageFit>,
    over: Vec<StageFit>,
    /// the generic loading record: its short `how`, its long `detail` and the engine record (`equiv`)
    nport: Option<(String, String, Value)>,
    why: Option<String>,
    retry: Option<(String, String)>,
    /// the family the retry leaves out (see [`GenericJob::skip_families`])
    retry_skip: Option<String>,
    rejected: Option<String>,
}

fn short(s: &str) -> String {
    let one: String = s.chars().map(|c| if c == '\n' || c == '\r' { ' ' } else { c }).collect();
    let one = one.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut t = one.chars().take(240).collect::<String>();
    if one.chars().count() > 240 {
        t.push_str("...");
    }
    t
}

fn sig(x: f64) -> f64 {
    if !x.is_finite() || x == 0.0 {
        return x;
    }
    format!("{x:.3e}").parse().unwrap_or(x)
}

fn note(o: &mut GenericOut, stage: &str, family: &str, err: Option<f64>, limit: Option<f64>, over_limit: bool, why: &str) {
    o.attempts.push(Attempt { stage: stage.into(), family: family.into(), err, limit, over_limit, why: short(why) });
}

fn stage_fit(o: EquivOut) -> StageFit {
    let equiv = o.equiv.clone();
    let class = o.class.clone().unwrap_or_else(|| class_of_equiv(equiv.as_ref().unwrap_or(&Value::Null)).to_string());
    StageFit {
        class,
        family: if o.family.is_empty() { "nport".into() } else { o.family.clone() },
        err: Some(sig(o.err)),
        limit: if o.limit > 0.0 { Some(o.limit) } else { None },
        over_limit: o.over_limit,
        built_from_datasheet: o.built_from_datasheet,
        max: Some(sig(o.max)),
        how: o.how.clone(),
        detail: o.detail.clone(),
        equiv,
        params: o.params.clone(),
    }
}

fn accepted(o: &mut GenericOut, f: StageFit) {
    o.class = f.class.clone();
    o.family = f.family.clone();
    o.reason.clear();
    o.err = f.err;
    o.limit = f.limit;
    o.max = f.max;
    o.over_limit = f.over_limit;
    o.built_from_datasheet = f.built_from_datasheet;
    o.how = f.how.clone();
    o.detail = f.detail.clone();
    o.equiv = f.equiv.clone();
    o.params = f.params.clone();
}

/// Record an over-limit `params` fit as the approx fallback of `o`, flagged and with its real error: the live view still
/// runs the fitted device, and a family fit within its limits replaces it.
fn keep_params_fallback(o: &mut GenericOut, f: &StageFit) {
    accepted(o, f.clone());
    o.over_limit = true;
    o.reason = format!("over the limit: {}", short(&f.how));
}

/// Keep the vendor figures of a params run whose fit missed one, or that read an IGBT: a family's device is judged on them.
fn keep_figures(o: &mut GenericOut, verdict: &StageRes, out: &crate::validate::Outcome) {
    let missed = matches!(verdict, StageRes::Fit(f) if f.over_limit);
    o.figures = out.figures.clone().filter(|f| missed || f.is_igbt());
}

/// A family's fit after the simple fit of the part missed a figure: the same device from another bench is flagged when it
/// misses one of the same figures. Returns whether it does. The vendor's own network is compared with the vendor model itself.
fn judged(o: &GenericOut, f: StageFit) -> (StageFit, bool) {
    let why = o.figures.as_ref().filter(|_| f.family != "network").zip(f.equiv.as_ref()).and_then(|(figures, e)| figures.misses(e));
    match why {
        Some(why) => (StageFit { over_limit: true, how: format!("The {} fit misses the vendor model: {why}.", f.family), ..f }, true),
        None => (f, false),
    }
}

/// Whether a live class runs in the live view (the coverage report's rule).
fn live_class(class: &str) -> bool {
    matches!(class, "exact" | "approx" | "equivalent" | "functional")
}

/// Put a carried over-limit approx fit back on a record that ended without a better one: a later bench that failed or
/// timed out never removes the fit the device-class benches gave.
fn restore_params_fallback(o: GenericOut, fallback: &GenericOut) -> GenericOut {
    if live_class(&o.class) && ratio_of(o.err, o.limit) <= ratio_of(fallback.err, fallback.limit) {
        return o;
    }
    let tail = if o.reason.is_empty() || o.reason == fallback.reason { String::new() } else { format!("; {}", short(&o.reason)) };
    GenericOut { attempts: o.attempts, retries: o.retries, retry: None, retry_skip: None, dead: o.dead, ms: o.ms, reason: format!("{}{tail}", fallback.reason), ..fallback.clone() }
}

/// What a clean level-0 rerun decides after a relaxed run whose verdict was an over-limit `params` fit (`relaxed`): a
/// clean run that gives no params record leaves the relaxed fit, any other verdict counts.
fn clean_after_relaxed(relaxed: Option<&StageFit>, clean: StageRes) -> StageRes {
    match (relaxed, clean) {
        (Some(f), StageRes::None(_)) => StageRes::Fit(f.clone()),
        (_, clean) => clean,
    }
}

/// How far a candidate is from its limit: `err / limit` (the raw error when the template has no single limit).
fn ratio(f: &StageFit) -> f64 {
    ratio_of(f.err, f.limit)
}

fn ratio_of(err: Option<f64>, limit: Option<f64>) -> f64 {
    let e = err.unwrap_or(0.0);
    limit.filter(|l| *l > 0.0).map_or(e, |l| e / l)
}

/// The params verdict of one validation: a fit (exact / approx) with its error and limit,
/// `accurate-only` when the live view has no direct map, or a reason why there is no params record.
fn params_verdict(out: &crate::validate::Outcome) -> StageRes {
    let Some(rec) = pool::params_record(out) else {
        return StageRes::None(format!("params: {}", if out.reason.is_empty() { out.status.clone() } else { short(&out.reason) }));
    };
    let class = rec.get("class").and_then(|v| v.as_str()).unwrap_or("").to_string();
    match class.as_str() {
        "exact" | "approx" => {
            let (err, limit, over) = if let Some(f) = &out.fit {
                // a fit with a per-measure limit table stores `norm` (error / limit, 1.0 = at the limit),
                // `limit: 1.0` and `over_limit`; a fit without one is accepted by its own gates
                let norm_worst = rec.get("norm").and_then(|n| n.as_object()).and_then(|m| m.values().filter_map(|v| v.as_f64()).fold(None, |a: Option<f64>, x| Some(a.map_or(x, |y| y.max(x)))));
                let over = rec.get("over_limit").and_then(|v| v.as_bool()).unwrap_or(false);
                match norm_worst {
                    Some(w) => (Some(sig(w)), Some(1.0), over),
                    None => (Some(sig(f.max_err)), None, over),
                }
            } else {
                let worst = out.engine.as_ref().map(|e| e.worst).filter(|x| x.is_finite()).map(sig);
                let over = out.engine.as_ref().is_some_and(|e| !e.pass);
                (worst, Some(1.0), over)
            };
            let how = rec
                .get("note")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("live-view `{}` parameters measured from the vendor model's benches", rec.get("type").and_then(|v| v.as_str()).unwrap_or("device")));
            // a fit over the new limits: its real errors (measurement, unit, ratio to the limit) stay in the
            // long `detail` text; the short `how` keeps the fit sentence
            let detail = if over { out.fit.as_ref().map(crate::ic::over_limit_detail).unwrap_or_default() } else { String::new() };
            let max = out.fit.as_ref().map(|f| sig(f.max_err));
            StageRes::Fit(StageFit { class, family: "params".into(), err, limit, over_limit: over, built_from_datasheet: false, max, how, detail, equiv: None, params: Some(rec) })
        }
        "accurate-only" => {
            let why = rec.get("note").and_then(|v| v.as_str()).unwrap_or("the live view has no direct map for this model").to_string();
            StageRes::AccurateOnly(why)
        }
        _ => StageRes::None(format!("params: {}", if out.reason.is_empty() { out.status.clone() } else { short(&out.reason) })),
    }
}

pub struct GenericWorker {
    validate: Worker,
    equiv: EquivWorker,
    pub dead: bool,
}

impl GenericWorker {
    pub fn new(search: Vec<PathBuf>) -> GenericWorker {
        GenericWorker { validate: Worker::new(search.clone()), equiv: EquivWorker::new(search), dead: false }
    }

    /// Measure one model: params stage, then two-terminal equivalents or the multi-pin families, or the model
    /// families for `.model` cards and accurate-only entries. Returns a retry request when the worker must be
    /// restarted (ngspice died or hung) or the raw text killed ngspice.
    pub fn run(&mut self, job: &GenericJob) -> GenericOut {
        let t0 = Instant::now();
        crate::equiv_multi::fixed_steps(fixes_steps(job));
        crate::ng::job_starts(Duration::from_secs(job.limit));
        let mut o = GenericOut::base(job);
        // the record keeps the catalog's kind
        let kind = measured_kind(job);
        let measured = (kind != job.kind).then(|| GenericJob { kind: kind.into(), ..job.clone() });
        o.retry = self.run_flow(measured.as_ref().unwrap_or(job), &mut o);
        if let Some(r) = o.retry.clone() {
            o.reason = format!("retry: {r}; {}", o.reason);
        }
        // an ngspice timeout or death leaves the worker's engine in a state where later runs can hang: the pool
        // retires the worker after this record even when the record itself is a fit
        o.dead = self.dead;
        o.ms = t0.elapsed().as_millis() as u64;
        o
    }

    fn params_stage(&mut self, job: &GenericJob, o: &mut GenericOut) -> StageRes {
        let vjob = Job {
            id: job.id.clone(),
            mpn: job.mpn.clone(),
            kind: job.kind.clone(),
            ty: job.ty.clone(),
            path: job.path.clone(),
            line: job.line,
            pins: job.pins.clone(),
            raw_failed: (job.repair == "converted").then(|| ("a previous attempt died on the raw text".to_string(), String::new(), String::new())),
            relax: if job.repair == "relax" { 3 } else { 0 },
            skip: vec![],
        };
        self.validate.timeout = Duration::from_secs(job.timeout.max(1));
        let out = self.validate.validate(&vjob);
        self.dead |= self.validate.dead;
        let relaxed = job.repair == "relax" || self.validate.used_level > 0;
        if out.retry {
            // the raw vendor text made ngspice unusable: more time when it only ran out of it, else the converted text
            return StageRes::Retry(raw_repair(job, &out.reason), format!("params: the raw text stopped ngspice ({})", short(&out.reason)));
        }
        if out.status == "encrypted" {
            return StageRes::Encrypted;
        }
        let mut verdict = params_verdict(&out);
        keep_figures(o, &verdict, &out);
        // a dead params worker that gave a fit keeps it (an extra bench timed out after the fit);
        // with no fit the retry ladder starts a fresh worker.
        if out.dead {
            match &verdict {
                StageRes::Fit(_) | StageRes::AccurateOnly(_) => return verdict,
                _ => return StageRes::Retry(next_repair(job, "params", &out.reason), format!("params: {}", short(&out.reason))),
            }
        }
        // A relaxed or split run (relax level 3 after a timeout: a 4x coarser sweep at reltol 3e-3; a split
        // DC sweep) cannot decide the exact tolerance. When it misses the limit or gives no params record at
        // all, one clean run at level 0 decides instead, and that verdict counts (a forced start must give
        // the same class as a plain start). The relaxed try stays in `attempts`.
        let missed = match &verdict {
            StageRes::Fit(f) => f.over_limit,
            StageRes::AccurateOnly(_) => false,
            _ => true,
        };
        if relaxed && missed {
            // the over-limit fit of the relaxed run is the fallback a clean run that cannot decide keeps
            let relaxed_fit = match &verdict {
                StageRes::Fit(f) if f.over_limit => Some(f.clone()),
                _ => None,
            };
            match &verdict {
                StageRes::Fit(f) => note(o, "params", &f.family, f.err, f.limit, f.over_limit, &f.how),
                StageRes::None(why) => note(o, "params", "params", None, None, false, why),
                _ => {}
            }
            let clean_job = Job { relax: 0, ..vjob.clone() };
            let clean = self.validate.validate(&clean_job);
            self.dead |= self.validate.dead;
            if clean.retry {
                // the raw text stopped ngspice: carry the relaxed fit as the fallback the retry ladder keeps
                if let Some(f) = &relaxed_fit {
                    keep_params_fallback(o, f);
                }
                return StageRes::Retry(raw_repair(job, &clean.reason), format!("params: the raw text stopped ngspice ({})", short(&clean.reason)));
            }
            if clean.dead {
                // it died before a verdict: the relaxed fit stands (the worker is dead after this record)
                if let Some(f) = &relaxed_fit {
                    note(o, "params", "params", None, None, false, &format!("params: clean level-0 run after a relaxed verdict: {}; kept the relaxed fit", short(&clean.reason)));
                    return StageRes::Fit(f.clone());
                }
                // the part only timed out in the clean run: the retry ladder (longer limit, fresh worker) decides
                return StageRes::Retry(next_repair(job, "params", &clean.reason), format!("params: clean level-0 run after a relaxed verdict: {}", short(&clean.reason)));
            }
            let clean_verdict = params_verdict(&clean);
            if !matches!(clean_verdict, StageRes::None(_)) {
                keep_figures(o, &clean_verdict, &clean);
            }
            if let StageRes::None(why) = &clean_verdict {
                if relaxed_fit.is_some() {
                    note(o, "params", "params", None, None, false, &format!("{why}; clean level-0 run after a relaxed verdict gave no params record; kept the relaxed fit"));
                }
            }
            verdict = clean_after_relaxed(relaxed_fit.as_ref(), clean_verdict);
        }
        verdict
    }

    fn equiv_stage(&mut self, job: &GenericJob, figures: Option<Figures>) -> StageRes {
        self.equiv.figures = figures;
        let ejob = EquivJob { id: job.id.clone(), mpn: job.mpn.clone(), kind: job.kind.clone(), path: job.path.clone(), line: job.line, native_only: converted_text(job), mode: String::new() };
        self.equiv.timeout = Duration::from_secs(job.timeout.max(1));
        self.equiv.no_clamp = job.skip_families.iter().any(|f| f == CLAMP_BENCH);
        let o = self.equiv.run(&ejob);
        self.dead |= self.equiv.dead;
        if o.status == "fit" {
            return StageRes::Fit(stage_fit(o));
        }
        let reason = o.reason.clone();
        if o.dead {
            return StageRes::Retry(next_repair(job, "equiv", &reason), format!("equiv: {}", short(&reason)));
        }
        if reason.starts_with("encrypted") {
            return StageRes::Encrypted;
        }
        StageRes::None(format!("equiv: {}", short(&reason)))
    }

    /// Why an amplifier fit is no live part: it leaves a pin open that the part needs. None when it does not, and the record then names the
    /// pins without effect.
    fn open_pin(&mut self, job: &GenericJob, f: &mut StageFit) -> Option<String> {
        if !matches!(f.family.as_str(), "params" | "opamp" | "gainamp" | "compset") {
            return None;
        }
        // a bench that ended ngspice after the fit leaves the names alone to decide
        self.equiv.dead |= self.dead;
        let ejob = EquivJob { id: job.id.clone(), mpn: job.mpn.clone(), kind: job.kind.clone(), path: job.path.clone(), line: job.line, native_only: converted_text(job), mode: String::new() };
        self.equiv.timeout = Duration::from_secs(job.timeout.max(1));
        let v = self.equiv.open_pins(&ejob, f.equiv.as_ref(), f.params.as_ref())?;
        self.dead |= self.equiv.dead;
        if v.needed.is_none() {
            f.how.push_str(&v.text());
        }
        v.needed
    }

    fn multi_stage(&mut self, job: &GenericJob, mode: &str) -> MultiStage {
        // the bench of a MOSFET read an IGBT: the families take it as one, whatever the catalog calls it
        let kind = if job.figures.as_ref().is_some_and(|f| f.is_igbt()) { "igbt".into() } else { job.kind.clone() };
        let ejob = EquivJob { id: job.id.clone(), mpn: job.mpn.clone(), kind, path: job.path.clone(), line: job.line, native_only: converted_text(job), mode: mode.into() };
        self.equiv.timeout = Duration::from_secs(job.timeout.max(1));
        self.equiv.circuit_first = circuit_first(job);
        self.equiv.no_circuit = job.repair == "pins";
        self.equiv.no_converter = !converter_runs(&job.repair, job.attempt);
        let r = self.equiv.run_multi(&ejob, &job.skip_families);
        self.dead |= r.dead;
        let mut s = MultiStage::default();
        if let Some(o) = r.chosen {
            s.chosen = Some(stage_fit(o));
            return s;
        }
        if let Some(o) = r.nport {
            s.nport = Some((o.how.clone(), o.detail.clone(), o.equiv.clone().unwrap_or(Value::Null)));
        }
        s.why = r.why.map(|w| short(&w));
        for o in r.over {
            s.over.push(stage_fit(o));
        }
        if r.dead {
            let why = r.rejected.as_ref().map(|x| short(&x.reason)).or_else(|| s.why.clone()).unwrap_or_else(|| "ngspice died".into());
            // A family that left the worker dead (a bench timeout) a second time is left out of the next reading,
            // on the raw text, so the families after it (the vendor's own network) fit on a healthy engine:
            // OPA818 and LMH6552 fit as networks, while the op-amp family before it times out on them.
            // The first dead reading gets the normal retry: a slower bench often finishes on the converted text
            // (OPA858's zout timeout on the raw text, then an op-amp fit).
            match family_to_skip(job, r.failed_family.as_deref()) {
                Some(f) => {
                    s.retry = Some((String::new(), format!("families: {why}")));
                    s.retry_skip = Some(f.into());
                }
                None => s.retry = Some((next_repair(job, "multi", &why), format!("families: {why}"))),
            }
            return s;
        }
        if s.nport.is_none() {
            if let Some(rej) = r.rejected {
                s.rejected = Some(format!("families: {}", short(&rej.reason)));
            }
        }
        s
    }

    /// The model families (`Family::serves_models`): `.model` cards and accurate-only entries fitted from measured
    /// curves. No-op returning None while no such family is registered.
    fn accurate_stage(&mut self, job: &GenericJob) -> StageRes {
        let loaded = match load_vendor_deck(job) {
            Ok(l) => l,
            Err(m) => {
                return if m.starts_with("encrypted") { StageRes::Encrypted } else { StageRes::None(format!("model: {m}")) };
            }
        };
        let ejob = EquivJob { id: job.id.clone(), mpn: job.mpn.clone(), kind: job.kind.clone(), path: job.path.clone(), line: job.line, native_only: matches!(job.repair.as_str(), "converted" | "model-converted"), mode: "accurate".into() };
        let mut why: Option<String> = None;
        let mut over: Vec<StageFit> = vec![];
        // a retry on the converted text runs the Native deck by itself, as the accurate family's own sample driver does
        // for a raw-fatal card (`--mode native`): the card's conversion may be flagged partial, yet the Native deck is
        // the one that measures it (e.g. a Micro-Cap card whose `T_ABS` expression needs the converted `.param`s)
        let converted = matches!(job.repair.as_str(), "converted" | "model-converted");
        let modes: Vec<Mode> = if converted { vec![Mode::Native] } else { loaded.modes.clone() };
        for mode in modes {
            let (d, model) = match mode {
                Mode::Ltpsa => (&loaded.raw, loaded.name.clone()),
                Mode::Native => (&loaded.conv.deck, loaded.conv.native_name(&loaded.name).to_string()),
            };
            let mut rig = crate::equiv_multi::PinRig { deck: d, mode, model, nodes: vec!["0".into(); loaded.pins.len()], timeout: Duration::from_secs(job.timeout.max(1)), dead: false, params: vec![], gentle: false };
            match crate::equiv_multi::try_model_families(&ejob, &mut rig, &loaded.pins) {
                Ok(t) => {
                    self.dead |= rig.dead;
                    if let Some(o) = t.chosen {
                        return StageRes::Fit(stage_fit(o));
                    }
                    over.extend(t.over.into_iter().map(stage_fit));
                    if let Some(w) = t.why {
                        why = Some(w);
                    }
                }
                Err(f) => {
                    self.dead |= rig.dead;
                    why = Some(format!("model bench: {}", short(&f.message)));
                    if self.dead {
                        break;
                    }
                }
            }
        }
        if self.dead {
            let why = why.unwrap_or_else(|| "ngspice died".into());
            return StageRes::Retry(next_repair(job, "accurate", &why), format!("model: {why}"));
        }
        if let Some(o) = over.into_iter().min_by(|a, b| ratio(a).partial_cmp(&ratio(b)).unwrap_or(std::cmp::Ordering::Equal)) {
            return StageRes::Fit(o);
        }
        // a diode card no live diode takes (LTspice's ideal diode): the card as a network of one element
        if let Some((d, model)) = crate::cardnet::diode_deck(&loaded.raw, &loaded.name) {
            let pins = ["a".to_string(), "k".to_string()];
            let mut rig = crate::equiv_multi::PinRig { deck: &d, mode: Mode::Ltpsa, model, nodes: vec!["0".into(); 2], timeout: Duration::from_secs(job.timeout.max(1)), dead: false, params: vec![], gentle: false };
            let r = crate::equiv_multi::try_network_only(&ejob, &mut rig, &pins);
            self.dead |= rig.dead;
            if let Ok(o) = r.map(|t| t.chosen) {
                if let Some(o) = o {
                    return StageRes::Fit(stage_fit(o));
                }
            }
        }
        StageRes::None(why.unwrap_or_else(|| "model: no family fits".into()))
    }

    /// An encrypted model: a datasheet stand-in, else class `encrypted`. The vendor text is never opened or run. Also for
    /// a model whose catalog entry is not flagged and whose encryption shows only when its file is read (SIMetrix).
    fn encrypted_flow(&self, job: &GenericJob, o: &mut GenericOut) {
        let ejob = EquivJob { id: job.id.clone(), mpn: job.mpn.clone(), kind: job.kind.clone(), path: job.path.clone(), line: job.line, native_only: false, mode: "encrypted".into() };
        if let Some(found) = crate::equiv_multi::try_encrypted(&ejob, &job.pins) {
            let f = stage_fit(found);
            note(o, "datasheet", &f.family, f.err, f.limit, f.over_limit, &f.how);
            accepted(o, f);
            // a datasheet-built stand-in says so; a nominal value from the maker's part-number code is not a
            // datasheet record and leaves `built_from_datasheet` false
            let built = if o.built_from_datasheet { "datasheet-built" } else { "part-number-built" };
            let over = if o.over_limit { format!(", over its limit ({})", short(&o.how)) } else { String::new() };
            o.reason = format!("the vendor model is encrypted; the live view runs the {built} {} stand-in{over}", o.family);
            return;
        }
        o.class = "encrypted".into();
        o.family = "none".into();
        o.reason = "the vendor file is encrypted; no datasheet stand-in".into();
    }

    fn run_flow(&mut self, job: &GenericJob, o: &mut GenericOut) -> Option<String> {
        o.figures = job.figures.clone();
        // a Cadence-encrypted vendor file is never opened or run: only a datasheet family may build a stand-in for it.
        // A stand-in counts as live (its own class, flagged `built_from_datasheet`); encrypted stays for no stand-in.
        if job.encrypted {
            self.encrypted_flow(job, o);
            return None;
        }
        let is_model = job.ty.starts_with("model:");
        // an inverter or buffer without supply pins has two pins and is no two-terminal part: the gate families are its own
        let gate = job.pins.len() == 2 && crate::equiv_multi::gate_of(&job.mpn, &job.pins).is_some();
        // one pin: the second terminal is the circuit ground inside the model
        let two = !gate && (equiv::signal_pins(&job.pins).len() == 2 || job.pins.len() == 1);
        let multi = (3..=64).contains(&job.pins.len()) || gate;
        // the family-only attempt (`family_only_repair`) runs the families alone on a fresh worker: every
        // params attempt died on the worker's ngspice, which a timeout leaves dead for the rest of the process; the
        // engine of the families is only healthy in a fresh worker, so the fallback is a driver attempt, not an
        // in-attempt branch after the dead params stage.
        let family_only = matches!(job.repair.as_str(), "family" | "family-converted");
        let mut candidates: Vec<StageFit> = vec![];
        let mut nport: Option<(String, String, Value)> = None;
        let mut reasons: Vec<String> = vec![];
        let mut accurate_only: Option<String> = None;
        // a gain amplifier the device-class benches diagnosed: the multi-pin families read it without the
        // current-feedback follower probes (see the params stage below)
        let mut opamp_vfa_only = false;
        // the fit of the device-class benches left a pin open that the part needs
        let mut open_pin = false;

        // 1. the device-class params benches. Model cards always. A subckt only for the kinds whose params route can
        //    fit a live device (the discretes, op-amp, comparator, regulator, reference): a logic, timer or other
        //    subckt is the multi-pin families' part, the generic/digital bench cannot yield a params fit for it, and
        //    on a slow model it costs a whole bench timeout before the families run. A family-only attempt
        //    (`family_only_repair`) skips them: the ladder was used up on them.
        let params_applies = !family_only && (is_model || !matches!(job.kind.as_str(), "other" | "logic" | "timer")) && !crate::ic::gain::is_gain_series(&job.mpn);
        // a retry that leaves a family out (the op-amp family left ngspice dead twice: OPA818) does not re-run the
        // params benches: the earlier readings gave no fit there, and a params bench that times out in this attempt
        // would end the run before the families after the skipped one (the vendor's network) get their turn
        if params_applies && !alone(&job.repair) && !job.repair.starts_with("model") && job.skip_families.is_empty() {
            match self.params_stage(job, o) {
                StageRes::Fit(mut f) if !f.over_limit => match self.open_pin(job, &mut f) {
                    None => {
                        note(o, "params", &f.family, f.err, f.limit, false, &f.how);
                        accepted(o, f);
                        return None;
                    }
                    Some(why) => {
                        note(o, "params", &f.family, f.err, f.limit, false, &why);
                        o.reason = why.clone();
                        if self.dead {
                            return Some("network".into());
                        }
                        reasons.push(why);
                        open_pin = true;
                    }
                },
                StageRes::Fit(f) => {
                    note(o, "params", &f.family, f.err, f.limit, f.over_limit, &f.how);
                    // over the new limits: a family fit within its limits may still make it `equivalent`; this
                    // approx fit is kept as the fallback, carried through the retry ladder if the family benches fail
                    keep_params_fallback(o, &f);
                    candidates.push(f);
                }
                StageRes::AccurateOnly(why) => {
                    note(o, "params", "params", None, None, false, &why);
                    accurate_only = Some(why);
                }
                StageRes::None(why) => {
                    // a part the device-class benches read as a gain amplifier, not a unity-gain follower: the
                    // op-amp family reads it with the voltage-feedback follower search only. Its current-feedback
                    // probe hangs ngspice on such a part (LT1882: a 15/-15 V follower bench with a 1 kOhm feedback
                    // resistor), and that leaves the worker dead before the vendor's own network gets its turn
                    if why.contains("Gain amplifier, not a unity-gain follower") {
                        opamp_vfa_only = true;
                    }
                    note(o, "params", "params", None, None, false, &why);
                    reasons.push(why);
                }
                StageRes::Encrypted => {
                    self.encrypted_flow(job, o);
                    return None;
                }
                StageRes::Retry(repair, why) => {
                    note(o, "params", "params", None, None, false, &why);
                    o.reason = why;
                    return Some(repair);
                }
            }
        }
        // the params benches gave an over-limit fit and left the worker dead (an extra bench timed out): the families run
        // alone on a fresh worker, and the fit is the fallback carried there
        if self.dead {
            if let Some(next) = family_only_repair(job, &job.repair, 0).filter(|_| !candidates.is_empty()) {
                return Some(next);
            }
            return self.finish(o, candidates, None, accurate_only, reasons, is_model);
        }

        // 2. model families: `.model` cards (accurate-only BSIM / other-level models) and accurate-only results
        if is_model || accurate_only.is_some() {
            if equiv_multi_serves_models() {
                match self.accurate_stage(job) {
                    StageRes::Fit(f) => {
                        let (f, _) = judged(o, f);
                        note(o, "accurate", &f.family, f.err, f.limit, f.over_limit, &f.how);
                        if !f.over_limit {
                            accepted(o, f);
                            return None;
                        }
                        candidates.push(f);
                    }
                    StageRes::Retry(repair, why) => {
                        note(o, "accurate", "accurate", None, None, false, &why);
                        o.reason = why;
                        return Some(repair);
                    }
                    StageRes::Encrypted => {
                        self.encrypted_flow(job, o);
                        return None;
                    }
                    StageRes::AccurateOnly(why) | StageRes::None(why) => {
                        if !why.is_empty() {
                            // the reason of an accurate-only card names the card's level: the attempt says why no fit came
                            note(o, "accurate", "accurate", None, None, false, &why);
                            reasons.push(why);
                        }
                    }
                }
            }
            if is_model {
                // a `.model` card has no two-terminal equivalent or multi-pin family: finish here
                return self.finish(o, candidates, None, accurate_only, reasons, is_model);
            }
        }

        // 3. two-terminal equivalents (`equiv.rs`: cap, ind, res, mov, diode)
        if two && !alone(&job.repair) {
            match self.equiv_stage(job, o.figures.clone()) {
                StageRes::Fit(f) => {
                    let (f, _) = judged(o, f);
                    note(o, "equiv", &f.family, f.err, f.limit, f.over_limit, &f.how);
                    if !f.over_limit {
                        accepted(o, f);
                        return None;
                    }
                    candidates.push(f);
                }
                StageRes::None(why) => {
                    note(o, "equiv", "equiv", None, None, false, &why);
                    reasons.push(why);
                }
                StageRes::Retry(repair, why) => {
                    note(o, "equiv", "equiv", None, None, false, &why);
                    let skip = clamp_to_skip(job, &why);
                    o.reason = why;
                    if skip {
                        o.retry_skip = Some(CLAMP_BENCH.into());
                        return Some(job.repair.clone());
                    }
                    return Some(repair);
                }
                StageRes::Encrypted => {
                    self.encrypted_flow(job, o);
                    return None;
                }
                StageRes::AccurateOnly(why) => reasons.push(why),
            }
        }

        // 4. multi-pin families (`equiv_multi::families`), or the N-port fallback of the last retry
        let not_two = reasons.iter().any(|r| r.contains("not-2-pin"));
        if multi || (two && not_two) || alone(&job.repair) {
            let mode = if job.repair.starts_with("blocks") {
                "blocks"
            } else if alone(&job.repair) {
                job.repair.as_str()
            } else if opamp_vfa_only {
                "multi-vfa"
            } else {
                "multi"
            };
            // a family's device that misses the figures the simple fit missed is no better: it is noted and the families after
            // it have their turn
            let mut turn = GenericJob { figures: o.figures.clone(), ..job.clone() };
            // the op-amp family fits the same five pins, but for a part with both halves of a dual by name
            if open_pin && !crate::equiv_multi::two_amplifiers(&job.pins) {
                turn.skip_families.push("opamp".into());
            }
            let r = loop {
                let mut r = self.multi_stage(&turn, mode);
                let Some(f) = r.chosen.take() else { break r };
                let (mut f, missed) = judged(o, f);
                if !missed {
                    let Some(why) = self.open_pin(job, &mut f) else {
                        r.chosen = Some(f);
                        break r;
                    };
                    if self.dead {
                        r.retry = Some(("network".into(), why));
                        break r;
                    }
                    note(o, "family", &f.family, f.err, f.limit, false, &why);
                    reasons.push(why);
                    if turn.skip_families.contains(&f.family) {
                        break r;
                    }
                    turn.skip_families.push(f.family);
                    continue;
                }
                if self.dead || turn.skip_families.contains(&f.family) {
                    r.over.push(f);
                    break r;
                }
                turn.skip_families.push(f.family.clone());
                note(o, "family", &f.family, f.err, f.limit, true, &f.how);
                candidates.push(f);
            };
            if let Some(n) = r.nport {
                note(o, "nport", "nport", None, None, false, r.why.as_deref().unwrap_or("generic loading model"));
                nport = Some(n);
            }
            if let Some((repair, why)) = r.retry {
                note(o, "family", "families", None, None, false, &why);
                o.reason = why;
                o.retry_skip = r.retry_skip.clone();
                return Some(repair);
            }
            if let Some(why) = r.rejected {
                if why.starts_with("families: encrypted") {
                    self.encrypted_flow(job, o);
                    return None;
                }
                note(o, "family", "families", None, None, false, &why);
                reasons.push(why);
            }
            if let Some(why) = r.why {
                reasons.push(why);
            }
            for f in r.over {
                note(o, "family", &f.family, f.err, f.limit, true, &f.how);
                candidates.push(f);
            }
            if let Some(f) = r.chosen {
                note(o, "family", &f.family, f.err, f.limit, f.over_limit, &f.how);
                accepted(o, f);
                // a kept block whose fitted figure is over its limit (a truth table with a delay over 20 %): it runs as
                // functional, flagged, and the reason says so
                if o.over_limit {
                    o.reason = format!("over the limit: {}", short(&o.how));
                }
                return None;
            }
        }
        self.finish(o, candidates, nport, accurate_only, reasons, is_model)
    }

    /// Decide the final record of a model whose templates all missed their limits or did not apply: keep the best
    /// candidate (lowest error / limit) and flag it; the live class is what the live view would run (the N-port as
    /// placeholder, or nothing: none). A params fit that is over its tolerance stays `exact` / `approx`, flagged, as
    /// the coverage report counts it.
    fn finish(&mut self, o: &mut GenericOut, candidates: Vec<StageFit>, nport: Option<(String, String, Value)>, accurate_only: Option<String>, reasons: Vec<String>, is_model: bool) -> Option<String> {
        // a fit of the device-class benches that no family bettered: the live view runs the fitted device, flagged
        if let Some(b) = candidates.iter().find(|c| c.family == "params") {
            keep_params_fallback(o, b);
            for r in &reasons {
                o.reason.push_str(&format!("; {}", short(r)));
            }
            return None;
        }
        let best: Option<StageFit> = candidates.into_iter().min_by(|a, b| ratio(a).partial_cmp(&ratio(b)).unwrap_or(std::cmp::Ordering::Equal));
        let reason_tail = if reasons.is_empty() { String::new() } else { format!("; {}", reasons.join("; ")) };
        if let Some(b) = &best {
            o.family = b.family.clone();
            o.err = b.err;
            o.limit = b.limit;
            o.max = b.max;
            o.over_limit = true;
            o.how = b.how.clone();
            o.detail = b.detail.clone();
            o.equiv = b.equiv.clone();
            o.params = b.params.clone();
        }
        if let Some((how, detail, eq)) = nport {
            o.nport = Some(eq);
            o.class = "placeholder".into();
            if best.is_some() {
                o.reason = format!("over the limit: {}{reason_tail}; the live view falls back to the generic N-port", short(&o.how));
            } else {
                o.family = "nport".into();
                o.how = how;
                o.detail = detail;
                o.reason = if reasons.is_empty() { "no specific family fitted; the generic N-port loads the pins only".into() } else { reasons.join("; ") };
            }
            return None;
        }
        if best.is_some() {
            o.class = "none".into();
            o.reason = format!("over the limit: {}{reason_tail}", short(&o.how));
            return None;
        }
        if let Some(why) = accurate_only {
            o.class = "accurate-only".into();
            o.reason = why;
            return None;
        }
        let _ = is_model;
        o.class = "none".into();
        o.reason = if reasons.is_empty() { "no live-view template applies".into() } else { reasons.join("; ") };
        None
    }
}

/// The amplifier or comparator family the retry leaves out: it left ngspice dead a second time. The families after it
/// and the vendor's own network still get their turn (CLC412: the op-amp family, then the gain stage family). The network
/// itself is left out only for an op-amp or comparator, whose own families can still fit (THS6212).
fn family_to_skip<'a>(job: &GenericJob, failed: Option<&'a str>) -> Option<&'a str> {
    let f = failed?;
    let amplifier = matches!(f, "opamp" | "gainamp" | "fda" | "compset") || (f == "network" && amplifier(job));
    (job.attempt >= 1 && !alone(&job.repair) && amplifier && !job.skip_families.iter().any(|s| s == f)).then_some(f)
}

/// The name of the clamp bench in [`GenericJob::skip_families`].
const CLAMP_BENCH: &str = "clamp";

/// True when the retry leaves the clamp bench out: its current drive stopped ngspice a second time. The bench only looks for a
/// varistor. A part with two states at one current (a spark gap) has no operating point there, and its voltage sweep and
/// its own network still measure it.
fn clamp_to_skip(job: &GenericJob, why: &str) -> bool {
    job.attempt >= 1 && why.contains("equiv clamp") && !job.skip_families.iter().any(|f| f == CLAMP_BENCH)
}

/// A bench that ran into its time limit, as opposed to a text that stops ngspice.
fn out_of_time(why: &str) -> bool {
    why.contains("did not finish within") || why.contains("timeout")
}

/// The repair after the raw vendor text left ngspice unusable in the params stage.
fn raw_repair(job: &GenericJob, why: &str) -> String {
    if job.attempt == 0 && !amplifier(job) && out_of_time(why) {
        job.repair.clone()
    } else {
        "converted".into()
    }
}

/// The converter runs on every attempt that has not seen it stop: also on the first retry on the converted text, which a raw
/// text that stops ngspice before the converter leads to.
fn converter_runs(repair: &str, attempt: u32) -> bool {
    repair != "pins" && (repair != "converted" || attempt == 1)
}

/// A later attempt starts with the circuit a regulator or driver is made for, so a pin sweep that hangs cannot take its
/// turn (LT3015: its raw text stops ngspice, and the family benches of the converted text run out of time). Not after
/// that circuit had its turn.
fn circuit_first(job: &GenericJob) -> bool {
    job.attempt > 0 && matches!(job.repair.as_str(), "" | "relax") || job.attempt == 1 && job.repair == "converted"
}

/// The next repair rule after an ngspice death/hang in `stage`, for the attempt after `job.attempt`. A first run that
/// only ran out of time (`why`) goes again as it was, with more time: a repair is another check, and its verdict can
/// be another one (TPS51362: DC 0.01 % on the vendor text, 411,254 % on the converted text). A raw text that stops
/// ngspice does so again, so it goes on to its repair at once, and so does an op-amp or comparator: its families read
/// the converted text faster (OPA858).
pub fn next_repair(job: &GenericJob, stage: &str, why: &str) -> String {
    let used = job.repair.as_str();
    if job.attempt == 0 && !amplifier(job) && out_of_time(why) {
        return used.into();
    }
    let circuit = ["converter: ", "regulator circuit: ", "driver circuit: "].iter().any(|c| why.contains(c));
    match stage {
        "params" | "accurate" => {
            if used == "relax" {
                "converted".into()
            } else {
                "relax".into()
            }
        }
        "equiv" => {
            if used == "converted" {
                String::new()
            } else {
                "converted".into()
            }
        }
        _ => {
            if used == "blocks" {
                "blocks-converted".into()
            } else if used == "converted" && job.attempt == 1 && circuit {
                // the circuit went first on the converted text: the families have not had their turn on it
                "converted".into()
            } else if used == "converted" || alone(used) {
                "nport".into()
            } else if used != "pins" && circuit {
                // the vendor model stopped or ran out of time twice in its circuit: only the blocks of the part's own family are left, on the vendor text
                "pins".into()
            } else {
                "converted".into()
            }
        }
    }
}

fn equiv_multi_serves_models() -> bool {
    crate::equiv_multi::families().iter().any(|f| f.serves_models())
}

/// The vendor definition of a `.model` card or subckt, loaded for the model families (accurate-only stage).
struct Loaded {
    raw: crate::deck::Deck,
    conv: crate::convert::Converted,
    name: String,
    pins: Vec<String>,
    modes: Vec<Mode>,
}

fn load_vendor_deck(job: &GenericJob) -> Result<Loaded, String> {
    use crate::convert::convert;
    use crate::parse::{DefRef, Library};
    let mut lib = Library::with_search(default_search_dirs());
    lib.load_file(&job.path);
    let fid = lib.file_index(&job.path).ok_or_else(|| "cannot read the model file".to_string())?;
    if lib.files[fid].encrypted.is_some() {
        return Err("encrypted: the vendor file is encrypted".into());
    }
    let def = lib
        .at_line(fid, job.line)
        .or_else(|| if job.ty == "subckt" { lib.find_subckt(&job.mpn, Some(fid)).map(DefRef::Subckt) } else { lib.find_model(&job.mpn, Some(fid)).map(DefRef::Model) })
        .ok_or_else(|| format!("no definition at line {}", job.line))?;
    let (name, pins) = match def {
        DefRef::Model(i) => (lib.models[i].name.clone(), job.pins.clone()),
        DefRef::Subckt(i) => (lib.subckts[i].name.clone(), lib.subckts[i].pins.clone()),
    };
    let raw = crate::deck::closure_full(&mut lib, def);
    if raw.encrypted.is_some() {
        return Err("encrypted: the model body is encrypted".into());
    }
    if let Some((m, _, _)) = raw.missing.first() {
        return Err(format!("`{m}` is used but defined nowhere"));
    }
    let dialect = lib.files[fid].features.dialect().to_string();
    let conv = convert(&lib, &raw, &dialect);
    let mut modes: Vec<Mode> = vec![];
    if conv.required().is_none() {
        modes.push(Mode::Ltpsa);
    }
    if conv.unsupported().is_none() {
        modes.push(Mode::Native);
    }
    Ok(Loaded { raw, conv, name, pins, modes })
}

/// The worker: one `GenericJob` per stdin line, one `@@<GenericOut>` line back.
pub fn worker_main() -> i32 {
    worker_main_with(default_search_dirs())
}

pub fn worker_main_with(search: Vec<PathBuf>) -> i32 {
    let mut w = GenericWorker::new(search);
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let o = match serde_json::from_str::<GenericJob>(&line) {
            Ok(job) => {
                let _ = writeln!(out, "@@>job {}", job.id);
                let _ = out.flush();
                match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| w.run(&job))) {
                    Ok(o) => o,
                    Err(_) => {
                        // a bug in a fit must cost one entry, not the worker
                        let mut o = GenericOut::base(&job);
                        o.class = "none".into();
                        o.reason = "panic: the fit panicked on this model".into();
                        o
                    }
                }
            }
            Err(e) => {
                let mut o = GenericOut::default();
                o.class = "none".into();
                o.reason = format!("bad-job: {e}");
                o
            }
        };
        let _ = writeln!(out, "@@{}", serde_json::to_string(&o).unwrap_or_default());
        let _ = out.flush();
        if w.dead {
            return 3;
        }
    }
    0
}

// -------------------------------------------------------------------------------------------------- content hash

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// Content hash of one catalog entry for `--resume`: the model file's bytes, the catalog entry's id, part number,
/// kind, type, source, file, line and pin names, and the generator version. A changed file (or a rerun with a new
/// generator version) changes the hash and the record is made again.
pub fn content_hash(e: &Entry, path: &Path, file_hashes: &mut HashMap<PathBuf, u64>) -> String {
    // an encrypted vendor file is never opened: its hash is the catalog entry alone
    let fh = if e.encrypted {
        0
    } else {
        *file_hashes.entry(path.to_path_buf()).or_insert_with(|| std::fs::read(path).map(|b| fnv1a64(&b)).unwrap_or(0))
    };
    let mut buf: Vec<u8> = Vec::new();
    buf.extend_from_slice(format!("generic/{GENERIC_VERSION}\n").as_bytes());
    for s in [&e.id, &e.mpn, &e.kind, &e.ty, &e.source, &e.file, &e.pins.join(",")] {
        buf.extend_from_slice(s.as_bytes());
        buf.push(0);
    }
    buf.extend_from_slice(&(e.line as u64).to_le_bytes());
    buf.extend_from_slice(&fh.to_le_bytes());
    format!("{:016x}", fnv1a64(&buf))
}

// -------------------------------------------------------------------------------------------------- driver

/// What a run does, parsed from the command line or set by a test.
#[derive(Clone, Debug)]
pub struct RunCfg {
    pub catalog: PathBuf,
    pub out: PathBuf,
    pub jobs: usize,
    pub all: bool,
    pub resume: bool,
    pub kinds: Option<Vec<String>>,
    pub limit: Option<usize>,
    pub ids: Option<std::collections::HashSet<String>>,
    pub mpn: Option<String>,
    /// Per-bench ngspice timeout (seconds).
    pub timeout: u64,
    /// Driver watchdog per model attempt (seconds); 0 = [`watchdog_secs`].
    pub job_timeout: u64,
    /// Free RAM floor in bytes; jobs are not started under it.
    pub min_free_ram: u64,
    /// Progress lines also appended here.
    pub progress: Option<PathBuf>,
    /// Worker program and arguments (default: the running `bspice`, `models generic-worker`).
    pub worker: Option<(PathBuf, Vec<String>)>,
    /// Test hook: stop before starting jobs (the RAM gate).
    pub max_wait_secs: u64,
}

impl Default for RunCfg {
    fn default() -> RunCfg {
        RunCfg {
            catalog: PathBuf::new(),
            out: PathBuf::new(),
            jobs: 2,
            all: false,
            resume: false,
            kinds: None,
            limit: None,
            ids: None,
            mpn: None,
            timeout: DEFAULT_TIMEOUT,
            job_timeout: 0,
            min_free_ram: (MIN_FREE_RAM_GB * 1_073_741_824.0) as u64,
            progress: None,
            worker: None,
            max_wait_secs: 0,
        }
    }
}

fn opt<'a>(opts: &'a [(String, String)], names: &[&str]) -> Option<&'a str> {
    opts.iter().rev().find(|(k, _)| names.contains(&k.as_str())).map(|(_, v)| v.as_str())
}

fn flag(opts: &[(String, String)], flags: &[String], name: &str) -> bool {
    flags.iter().any(|f| f == name) || opts.iter().any(|(k, v)| k == name && (v == "1" || v == "true" || v.is_empty()))
}

fn kind_order() -> Vec<&'static str> {
    vec!["diode", "zener", "schottky", "led", "npn", "pnp", "jfet", "nmos", "pmos", "opamp", "comparator", "reference", "regulator", "timer", "logic", "other"]
}

fn all_kinds(cat: &Catalog) -> Vec<String> {
    let mut v: Vec<String> = kind_order().iter().filter(|k| cat.files.contains_key(**k)).map(|s| s.to_string()).collect();
    let mut rest: Vec<String> = cat.kinds().into_iter().filter(|k| !v.contains(k)).collect();
    rest.sort();
    v.extend(rest);
    v
}

fn read_ids(path: &Path) -> std::collections::HashSet<String> {
    std::fs::read_to_string(path).unwrap_or_default().lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()
}

/// Entries already covered by a stored live record (model-params fit or model-equiv record); used without `--all`.
fn covered_ids(cat: &Catalog) -> std::collections::HashSet<String> {
    let mut have = std::collections::HashSet::new();
    for kind in cat.kinds() {
        for (id, v) in pool::load_shards(&cat.dir.join("model-params"), &kind) {
            if v.get("class").and_then(|c| c.as_str()) != Some("accurate-only") && v.get("type").and_then(|t| t.as_str()).is_some_and(|t| !t.is_empty()) {
                have.insert(id);
            }
        }
        for (id, _) in pool::load_shards(&cat.dir.join("model-equiv"), &kind) {
            have.insert(id);
        }
    }
    have
}

/// The models of this run: every catalog entry with `--all`, else the entries without a live record yet.
fn select(cat: &Catalog, cfg: &RunCfg) -> Result<Vec<Entry>, String> {
    let kinds = cfg.kinds.clone().unwrap_or_else(|| all_kinds(cat));
    let covered = if cfg.all { Default::default() } else { covered_ids(cat) };
    let mut out: Vec<Entry> = vec![];
    for kind in &kinds {
        for e in cat.entries(kind)? {
            if !cfg.all && covered.contains(&e.id) {
                continue;
            }
            if cfg.ids.as_ref().is_some_and(|s| !s.contains(&e.id)) {
                continue;
            }
            if let Some(m) = &cfg.mpn {
                if e.mpn.to_ascii_lowercase() != *m && e.id != *m {
                    continue;
                }
            }
            out.push(e);
        }
    }
    out.sort_by(|a, b| (kind_order().iter().position(|k| *k == a.kind).unwrap_or(usize::MAX), &a.kind, &a.file, a.line, &a.id).cmp(&(kind_order().iter().position(|k| *k == b.kind).unwrap_or(usize::MAX), &b.kind, &b.file, b.line, &b.id)));
    if let Some(n) = cfg.limit {
        if out.len() > n {
            // an even sample over the whole selection
            let step = out.len() as f64 / n as f64;
            let picked: Vec<Entry> = (0..n).map(|i| out[(i as f64 * step) as usize].clone()).collect();
            out = picked;
        }
    }
    Ok(out)
}

/// Memory the system can give now (bytes); None where unknown.
pub fn available_memory() -> Option<u64> {
    sys::available()
}

/// Whether a run may start a job: free memory at or above the floor (unknown memory counts as enough).
pub fn ram_ok(free: Option<u64>, min_free: u64) -> bool {
    free.map_or(true, |f| f >= min_free)
}

/// Wait until the machine has `min_free` bytes free. `free` and `sleep` are parameters so the gate can be tested
/// without waiting on the real machine.
pub fn wait_for_ram(min_free: u64, label: &str, limit_secs: u64, mut free: impl FnMut() -> Option<u64>, mut sleep: impl FnMut(Duration), mut say: impl FnMut(&str)) -> bool {
    let t0 = Instant::now();
    let mut last_said: Option<Instant> = None;
    loop {
        let f = free();
        if ram_ok(f, min_free) {
            return true;
        }
        if limit_secs > 0 && t0.elapsed() >= Duration::from_secs(limit_secs) {
            return false;
        }
        if last_said.map_or(true, |t| t.elapsed() >= Duration::from_secs(20)) {
            say(&format!(
                "models generic: waiting for memory: {:.1} GB free, need {:.1} GB (task {label})",
                f.unwrap_or(0) as f64 / 1e9,
                min_free as f64 / 1e9
            ));
            last_said = Some(Instant::now());
        }
        sleep(Duration::from_secs(2));
    }
}

#[cfg(windows)]
mod sys {
    #[repr(C)]
    struct MemoryStatusEx {
        length: u32,
        memory_load: u32,
        total_phys: u64,
        avail_phys: u64,
        total_page_file: u64,
        avail_page_file: u64,
        total_virtual: u64,
        avail_virtual: u64,
        avail_extended_virtual: u64,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalMemoryStatusEx(buf: *mut MemoryStatusEx) -> i32;
    }
    pub fn available() -> Option<u64> {
        let mut m = MemoryStatusEx {
            length: std::mem::size_of::<MemoryStatusEx>() as u32,
            memory_load: 0,
            total_phys: 0,
            avail_phys: 0,
            total_page_file: 0,
            avail_page_file: 0,
            total_virtual: 0,
            avail_virtual: 0,
            avail_extended_virtual: 0,
        };
        // SAFETY: a MEMORYSTATUSEX of the right size with its length set, as the call requires
        (unsafe { GlobalMemoryStatusEx(&mut m) } != 0).then_some(m.avail_phys)
    }
}

#[cfg(target_os = "linux")]
mod sys {
    pub fn available() -> Option<u64> {
        let t = std::fs::read_to_string("/proc/meminfo").ok()?;
        let l = t.lines().find(|l| l.starts_with("MemAvailable:"))?;
        l.split_whitespace().nth(1)?.parse::<u64>().ok().map(|kb| kb * 1024)
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod sys {
    pub fn available() -> Option<u64> {
        None
    }
}

/// One worker process and the lines it answers.
pub(crate) struct WorkerProc {
    pub(crate) child: Child,
    pub(crate) stdin: ChildStdin,
    pub(crate) rx: Receiver<Option<String>>,
    pub(crate) done: usize,
}

pub(crate) fn spawn_worker(exe: &Path, args: &[String]) -> Option<WorkerProc> {
    let mut cmd = Command::new(exe);
    cmd.args(args).stdin(Stdio::piped()).stdout(Stdio::piped());
    match std::env::var_os("BSPICE_GENERIC_STDERR").and_then(|f| std::fs::OpenOptions::new().create(true).append(true).open(f).ok()) {
        Some(f) => cmd.stderr(Stdio::from(f)),
        None => cmd.stderr(Stdio::null()),
    };
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_4000); // CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS
    }
    let mut child = cmd.spawn().ok()?;
    let stdin = child.stdin.take()?;
    let stdout = child.stdout.take()?;
    let (tx, rx) = channel::<Option<String>>();
    std::thread::spawn(move || {
        for l in std::io::BufReader::new(stdout).lines() {
            match l {
                Ok(l) => {
                    if let Some(j) = l.strip_prefix("@@") {
                        if tx.send(Some(j.to_string())).is_err() {
                            return;
                        }
                    }
                }
                Err(_) => break,
            }
        }
        let _ = tx.send(None);
    });
    Some(WorkerProc { child, stdin, rx, done: 0 })
}

pub(crate) fn retire(proc: &mut Option<WorkerProc>) {
    if let Some(mut p) = proc.take() {
        let _ = p.child.kill();
        let _ = p.child.wait();
    }
}

enum AttemptRes {
    Out(GenericOut),
    /// The worker process died after taking the job.
    Crash,
    /// The worker did not answer within the job watchdog; it was killed.
    Hang,
    /// No worker could take the job (it could not start, or exited before answering).
    NoRun,
}

/// Run one attempt on the worker. Its processor time is added to `cpu`.
fn dispatch(proc: &mut Option<WorkerProc>, exe: &Path, args: &[String], job: &GenericJob, watchdog: Duration, cpu: &mut Option<f64>) -> AttemptRes {
    if proc.is_none() {
        *proc = spawn_worker(exe, args);
    }
    let Some(p) = proc.as_mut() else {
        return AttemptRes::NoRun;
    };
    let before = crate::ng::child_cpu(&p.child);
    let mut spent = |p: &WorkerProc| {
        if let (Some(a), Some(b)) = (before, crate::ng::child_cpu(&p.child)) {
            *cpu = Some(cpu.unwrap_or(0.0) + (b - a).max(0.0));
        }
    };
    let line = serde_json::to_string(job).unwrap_or_default();
    if writeln!(p.stdin, "{line}").and_then(|_| p.stdin.flush()).is_err() {
        retire(proc);
        return AttemptRes::NoRun;
    }
    let t0 = Instant::now();
    let limit = crate::ng::CpuLimit::new(watchdog, before);
    let mut started = false;
    loop {
        let Some(left) = limit.left(t0.elapsed().as_secs_f64(), crate::ng::child_cpu(&p.child)) else {
            spent(p);
            retire(proc);
            return AttemptRes::Hang;
        };
        match p.rx.recv_timeout(left) {
            Ok(Some(s)) => {
                if s.starts_with('>') {
                    started = true;
                    continue;
                }
                p.done += 1;
                spent(p);
                let o: GenericOut = match serde_json::from_str(&s) {
                    Ok(o) => o,
                    Err(e) => {
                        let mut o = GenericOut::base(job);
                        o.class = "none".into();
                        o.reason = format!("no-run: unreadable worker answer: {e}");
                        o.no_verdict = true;
                        o
                    }
                };
                return AttemptRes::Out(o);
            }
            Ok(None) | Err(RecvTimeoutError::Disconnected) => {
                spent(p);
                retire(proc);
                return if started { AttemptRes::Crash } else { AttemptRes::NoRun };
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

/// The retry ladder for a failure the driver itself saw (the worker crashed or hung on the job). The first retry is the
/// same check with more time: a crash or a hang on a busy machine says nothing about the model. After that the converted
/// text, then the N-port fallback for multi-pin subckts, the coarse convergence options for models, or the plain run
/// again for two-terminal parts. An op-amp or comparator goes to
/// the converted text at once, then to its families alone.
fn driver_repair(job: &GenericJob, attempt: u32, prev: &str) -> String {
    if amplifier(job) {
        // its own families fit on the converted text, and its pin search can use up the time (LM386)
        return match attempt {
            0 if prev != "converted" => "converted".into(),
            1 if (3..=64).contains(&job.pins.len()) => "family".into(),
            _ => String::new(),
        };
    }
    if attempt == 0 {
        return prev.into();
    }
    let is_model = job.ty.starts_with("model:");
    let multi = !is_model && (3..=64).contains(&job.pins.len());
    match prev {
        "converted" if multi => "nport".into(),
        "converted" if is_model => "relax".into(),
        "converted" => String::new(),
        "nport" => "nport".into(),
        _ => "converted".into(),
    }
}

/// The attempts after the ladder is used up on a `.model` card: the params benches stopped ngspice every time, so the
/// model families never had their turn. They run alone, on the raw text and then on the converted text.
fn model_only_repair(job: &GenericJob, prev: &str) -> Option<String> {
    if !job.ty.starts_with("model:") {
        return None;
    }
    match prev {
        "model" => Some("model-converted".into()),
        "model-converted" => None,
        _ => Some("model".into()),
    }
}

/// The attempt before the N-port: when the bench of another family stopped ngspice every time, the vendor's own network
/// never had its turn, so it runs alone once. When its own DC bench, a pin pair with the others open, was the one that never
/// ended, it runs once more from the ground pin ([`crate::equiv_multi::network::GROUND_MODE`]).
fn network_first(next: String, tried: &mut bool, acc: &[Attempt]) -> String {
    if next != "nport" || *tried {
        return next;
    }
    if acc.iter().any(|a| a.why.contains("network dc") && a.why.contains("did not finish")) {
        *tried = true;
        return crate::equiv_multi::network::GROUND_MODE.into();
    }
    if acc.iter().any(|a| own_bench(&a.why)) {
        return next;
    }
    *tried = true;
    "network".into()
}

/// A bench of the vendor's own network stopped ngspice.
fn own_bench(why: &str) -> bool {
    ["network dc", "network ac", "network op", "network tran", "network drive", "network powered", "network check"].iter().any(|b| why.contains(b))
}

/// A bench ran out of time or took ngspice down, not a deck that fails to load.
fn stopped(why: &str) -> bool {
    why.contains("no-run: timeout") || why.contains(" died in ") || why.starts_with("crash:") || why.starts_with("hang:")
}

/// The repair of an amplifier's last reading: the raw text with ngspice's own source steps, as in the first attempt.
const OWN_STEPS: &str = "own-steps";

/// The first attempt that went on for good was ngspice's adaptive source stepping: a retry has a fixed number of steps. The LT1993 has no
/// solution with those, and lost its place when a busy PC ended its first attempt: its last reading is one with [`OWN_STEPS`].
fn fixes_steps(job: &GenericJob) -> bool {
    job.attempt > 0 && job.repair != OWN_STEPS
}

/// The attempt after the network's own and before the N-port: when a bench stopped ngspice (or the worker died without a word), the families after it
/// never had their turn, so every family but the network runs once more on gentler benches (`PinRig::gentle`), on the raw
/// text and then on the converted text.
fn blocks_first(next: String, tried: &mut bool, acc: &[Attempt]) -> String {
    if next != "nport" || *tried || !acc.iter().any(|a| stopped(&a.why)) {
        return next;
    }
    *tried = true;
    "blocks".into()
}

/// A retry that runs one stage only: the N-port, the network, or every family but the network.
fn alone(repair: &str) -> bool {
    repair == "nport" || repair.starts_with("network") || repair.starts_with("blocks")
}

/// The attempt after the ladder is used up on a subcircuit no family got through, because the bench of its kind took the
/// attempts (an IGBT filed as a MOSFET) or the network check stopped ngspice: the families run on their gentle benches, see
/// [`blocks_first`].
fn families_left(job: &GenericJob, tried: &mut bool, acc: &[Attempt]) -> Option<String> {
    let multi = !job.ty.starts_with("model:") && !job.encrypted && (3..=64).contains(&job.pins.len());
    if !multi || *tried || acc.iter().any(|a| a.stage == "family" && !stopped(&a.why)) {
        return None;
    }
    *tried = true;
    Some("blocks".into())
}

fn amplifier(job: &GenericJob) -> bool {
    matches!(measured_kind(job), "opamp" | "comparator") && !job.ty.starts_with("model:")
}

/// The attempts of the ladder itself: an op-amp or comparator has no plain second run.
fn max_attempts(job: &GenericJob) -> u32 {
    MAX_ATTEMPTS - u32::from(amplifier(job))
}

/// The attempts a part gets: one more for the network-only retry, two for the gentle families on both texts, three when
/// they come after a ladder that never reached the N-port.
fn budget(max: u32, network: bool, blocks: bool, late: bool) -> u32 {
    max + u32::from(network) + if late { 3 } else if blocks { 2 } else { 0 }
}

/// The result of the network-only retry, when the families after it brought nothing at all.
fn or_held(o: GenericOut, held: Option<GenericOut>) -> GenericOut {
    match held {
        Some(h) if o.class == "none" && !o.no_verdict => GenericOut { attempts: o.attempts, retries: o.retries, ..h },
        _ => o,
    }
}

/// True when this attempt runs the converted vendor text only: the "converted" retry and the family-only attempt on
/// the converted text.
fn converted_text(job: &GenericJob) -> bool {
    matches!(job.repair.as_str(), "converted" | "family-converted" | "blocks-converted")
}

/// The attempts after the ladder is used up on a subcircuit that has a family stage (the multi-pin families
/// `equiv_multi::families`, or the two-terminal equivalent `equiv.rs`). Under load every params attempt can stop
/// ngspice (a bench timeout is fatal for the worker's process), so the ladder ends without the family stage ever
/// running, and a part the vendor's own network fits would be lost. The families run alone on a fresh worker (the
/// params stage is skipped; a timeout leaves the process's ngspice dead, so this must be another attempt, not a
/// branch after the dead params stage). The first reading uses the text the params ladder had settled on; a family
/// that left ngspice dead (the op-amp family: OPA818) is left out of the second reading (see `skip_families`), which
/// tries the other text. `.model` cards and their model families are `model_only_repair`'s part. `done` counts the
/// family-only attempts already started.
fn family_only_repair(job: &GenericJob, prev: &str, done: u32) -> Option<String> {
    if job.ty.starts_with("model:") {
        return None;
    }
    let multi = (3..=64).contains(&job.pins.len());
    let two = equiv::signal_pins(&job.pins).len() == 2;
    if !(multi || two) && prev != "nport" {
        return None;
    }
    if done >= 2 {
        return None;
    }
    if done == 0 {
        // the converted text when the last attempt already ran it (or the raw text stopped ngspice, or the params
        // retry had moved to the coarse options): the same text the params ladder had settled on
        return Some(if matches!(prev, "converted" | "relax" | "nport") { "family-converted".into() } else { "family".into() });
    }
    Some(if prev == "family" { "family-converted".into() } else { "family".into() })
}

/// The device class a model is measured as: an amplifier the catalog files as `other` gets the benches and families of its
/// class, and a regulator it files as an op-amp (LT1529_LT, `* OUT ADJ GND SDN IN`) those of a regulator.
fn measured_kind(job: &GenericJob) -> &str {
    match job.kind.as_str() {
        "other" => crate::ic::gain::series_kind(&job.mpn).unwrap_or("other"),
        // TSX339, TSX393: ST numbers its comparators so
        "opamp" if job.mpn.to_ascii_uppercase().starts_with("TSX3") => "comparator",
        "opamp" if !job.encrypted && has_regulator_pins(&crate::ic::header_comments_at(&job.path, job.line), job.pins.len()) => "regulator",
        kind => kind,
    }
}

/// The row of pin names above the subcircuit is an adjustable regulator's.
fn has_regulator_pins(header: &[String], npins: usize) -> bool {
    crate::ic::regulator_name_row(header, npins).is_some_and(|row| row.iter().any(|n| n.eq_ignore_ascii_case("adj")))
}

/// An op-amp or comparator whose ladder went to its families before the coarse convergence options were tried gets one
/// reading with them: the device-class benches of OPA141 and OPA549 finish only there. `tried`: every repair so far.
fn relax_left(job: &GenericJob, tried: &[String]) -> bool {
    amplifier(job) && !tried.iter().any(|r| r == "relax")
}

/// The network bench left for an amplifier whose pair sweep, with its supply pins open, did not pass: it compares on the supplies
/// ([`crate::equiv_multi::network::SUPPLIED_MODE`]).
fn on_supplies(o: &GenericOut) -> Option<&'static str> {
    use crate::equiv_multi::network::{HUNG_MODE, SUPPLIED_MODE};
    let sweep = |w: &str| ["network dc", "network ac", "network tran", "network held", "vendor dc"].iter().any(|b| w.contains(b));
    let any = |f: &dyn Fn(&str) -> bool| o.attempts.iter().map(|a| a.why.as_str()).chain([o.reason.as_str()]).any(f);
    if any(&|w| sweep(w) && (w.contains("timeout") || w.contains("did not finish") || w.contains(" died in "))) {
        return Some(HUNG_MODE);
    }
    let over = (o.family == "network" && o.over_limit) || o.attempts.iter().any(|a| a.family == "network" && a.over_limit);
    // a fit refused for an open pin has no other way to a live part
    (over || any(&|w| w.contains("network-run") || w.contains(crate::equiv_multi::openpins::REFUSED) || sweep(w))).then_some(SUPPLIED_MODE)
}

/// Seconds one attempt may take: six benches at their limit. An amplifier has two more families before the network, with
/// 45 s and 60 s of their own (LM386: killed before the network's turn).
fn watchdog_secs(timeout: u64, kind: &str) -> u64 {
    let families = if matches!(kind, "opamp" | "comparator") { 105 } else { 0 };
    timeout.saturating_mul(6).saturating_add(30 + families)
}

/// Run one model with its retry ladder on this thread's worker process. An amplifier that needed retries and is not live
/// gets one more reading with the coarse options (`relax_left`); its record stays unless that reading makes it live.
fn run_model(job: &GenericJob, cfg: &RunCfg, exe: &Path, args: &[String], proc: &mut Option<WorkerProc>, say: &dyn Fn(&str)) -> GenericOut {
    let mut cpu = None;
    let (o, tried) = run_ladder(job, cfg, exe, args, proc, say, None, &mut cpu);
    let mut o = o;
    // the last readings: the network of a part with supply pins on its supplies when the pair sweep with them open did not pass, and of an
    // amplifier the coarse options, then the gentle benches and ngspice's own steps when a bench had stopped ngspice
    let multi = !job.ty.starts_with("model:") && !job.encrypted && (3..=64).contains(&job.pins.len());
    let supplied = if amplifier(job) || (multi && crate::equiv_multi::network::has_supplies(&job.id, &job.mpn, &job.pins)) { on_supplies(&o) } else { None };
    for last in supplied.into_iter().chain(["hung", "relax", "blocks", OWN_STEPS]) {
        // the look at the vendor model with its supplies open never finished either: its supplies alone
        let last = if last == "hung" { crate::equiv_multi::network::HUNG_MODE } else { last };
        let hung = last == crate::equiv_multi::network::HUNG_MODE && Some(last) != supplied;
        let left = match last {
            _ if hung => supplied.is_some() && on_supplies(&o) == Some(last),
            "relax" => relax_left(job, &tried),
            "blocks" | OWN_STEPS => amplifier(job) && o.attempts.iter().any(|a| stopped(&a.why)),
            _ => true,
        };
        if o.no_verdict || (o.retries == 0 && Some(last) != supplied && !hung) || (live_class(&o.class) && !o.over_limit) || !left {
            continue;
        }
        let (mut r, _) = run_ladder(job, cfg, exe, args, proc, say, Some(last), &mut cpu);
        let attempts = [o.attempts.clone(), std::mem::take(&mut r.attempts)].concat();
        let better = live_class(&r.class) && !r.over_limit;
        o = GenericOut { attempts, retries: o.retries + 1, ms: o.ms + r.ms, ..if better { r } else { o } };
    }
    o.cpu_s = cpu.map(|s| (s * 100.0).round() / 100.0);
    o
}

/// The retry ladder itself, or the one attempt `only`. The RAM gate is checked before every attempt. Returns the final
/// record, with the attempts of every try merged, and the repairs tried.
#[allow(clippy::too_many_arguments)]
fn run_ladder(job: &GenericJob, cfg: &RunCfg, exe: &Path, args: &[String], proc: &mut Option<WorkerProc>, say: &dyn Fn(&str), only: Option<&str>, cpu: &mut Option<f64>) -> (GenericOut, Vec<String>) {
    let mut tried: Vec<String> = vec![];
    let o = run_attempts(job, cfg, exe, args, proc, say, only, &mut tried, cpu);
    (o, tried)
}

#[allow(clippy::too_many_arguments)]
fn run_attempts(job: &GenericJob, cfg: &RunCfg, exe: &Path, args: &[String], proc: &mut Option<WorkerProc>, say: &dyn Fn(&str), only: Option<&str>, tried: &mut Vec<String>, cpu: &mut Option<f64>) -> GenericOut {
    let mut acc: Vec<Attempt> = vec![];
    let max = max_attempts(job);
    // the approx fallback of an over-limit `params` fit, carried over the retry ladder: a retry that finds an
    // `equivalent` fit within its limits replaces it; a retry that ends without a live record keeps it
    let mut fallback: Option<GenericOut> = None;
    // families a retry leaves out of the multi-pin stage (a family whose own bench left ngspice dead)
    let mut skip_families: Vec<String> = vec![];
    // the vendor figures a fit missed
    let mut figures: Option<Figures> = None;
    // family-only attempts already started after the retry ladder was used up
    let mut family_only_done = if only.is_some() { 2 } else { 0 };
    // the attempts a worker took, and the tries no worker took
    let mut no_run = 0u32;
    let mut attempt = if only.is_some() { max - 1 } else { 0 };
    let mut repair = only.unwrap_or("").to_string();
    let mut network = false;
    let mut blocks = false;
    let mut late = false;
    // an op-amp or comparator goes through its own families first
    let amp = amplifier(job);
    let mut held: Option<GenericOut> = None;
    loop {
        tried.push(repair.clone());
        let ready = wait_for_ram(cfg.min_free_ram, &job.id, cfg.max_wait_secs, available_memory, |d| std::thread::sleep(d), say);
        if !ready {
            // the wait limit ran out with the machine under the memory floor: start no job, no verdict
            let mut o = GenericOut::base(job);
            o.class = "none".into();
            o.reason = format!("no-run: memory under the floor ({:.1} GB free, need {:.1} GB); no job was started", available_memory().unwrap_or(0) as f64 / 1e9, cfg.min_free_ram as f64 / 1e9);
            o.attempts = acc;
            o.attempts.push(Attempt { stage: "worker".into(), family: String::new(), err: None, limit: None, over_limit: false, why: "no-run: memory under the floor".into() });
            o.no_verdict = true;
            o.retries = attempt + no_run;
            return o;
        }
        let timeout = cfg.timeout.max(1).saturating_mul(1u64 << attempt.min(2)).min(900);
        let mut j = GenericJob { attempt, repair: repair.clone(), timeout, skip_families: skip_families.clone(), figures: figures.clone(), ..job.clone() };
        // a switching regulator runs in a converter as well, which takes minutes in ngspice
        let converter = converter_runs(&repair, attempt) && !alone(&repair) && crate::equiv_multi::switcher::plan_of(&job.kind, &job.pins).is_some();
        let circuit = repair != "pins"
            && !alone(&repair)
            && (crate::equiv_multi::driver::nets_of(&job.pins).is_some() || !crate::equiv_multi::linear::plans_of(&job.kind, &job.mpn, &job.pins).is_empty());
        let share = if converter { crate::equiv_multi::switcher::WALLS.iter().sum::<u32>() as u64 } else { 0 } + if circuit { 14 } else { 0 };
        let watchdog = if cfg.job_timeout > 0 { cfg.job_timeout } else { watchdog_secs(timeout, measured_kind(job)).saturating_add(timeout.saturating_mul(share)) };
        j.limit = watchdog;
        let res = dispatch(proc, exe, args, &j, Duration::from_secs(watchdog), cpu);
        match res {
            AttemptRes::Out(mut o) => {
                if let Some(f) = o.figures.take() {
                    figures = Some(f);
                }
                acc.append(&mut o.attempts);
                o.attempts = acc.clone();
                o.retries = attempt + no_run;
                if o.params.is_some() && o.family == "params" && o.class == "approx" {
                    fallback = Some(o.clone());
                }
                let mut one_less = false;
                if let Some(fam) = o.retry_skip.take() {
                    if !skip_families.contains(&fam) {
                        skip_families.push(fam);
                        one_less = true;
                    }
                }
                if let Some(next) = o.retry.take() {
                    let next = if attempt + 1 < max { network_first(next, &mut network, &acc) } else { next };
                    let next = if amp { next } else { blocks_first(next, &mut blocks, &acc) };
                    // each family left out is a reading of its own; there are five of them (`family_to_skip`)
                    if attempt + 1 < budget(max, network, blocks, late) || one_less {
                        retire(proc);
                        repair = next;
                        attempt += 1;
                        continue;
                    }
                    if let Some(next) = Some(()).filter(|_| !amp).and_then(|_| families_left(job, &mut blocks, &acc)).inspect(|_| late = true).or_else(|| model_only_repair(job, &repair)) {
                        retire(proc);
                        repair = next;
                        attempt += 1;
                        continue;
                    }
                    // the params benches (or the worker itself) stopped ngspice on every attempt: the
                    // families never had their turn, so they run alone on a fresh worker before the record is lost
                    if let Some(next) = family_only_repair(job, &repair, family_only_done) {
                        retire(proc);
                        repair = next;
                        family_only_done += 1;
                        attempt += 1;
                        continue;
                    }
                    o.class = "none".into();
                    o.reason = format!("retry attempts exhausted after {}: {}", attempt + 1, short(&o.reason));
                    o.no_verdict = false;
                    return match fallback.as_ref() {
                        Some(f) => restore_params_fallback(o, f),
                        None => or_held(o, held),
                    };
                }
                if o.dead {
                    retire(proc);
                }
                if !live_class(&o.class) || o.over_limit {
                    if let Some(f) = fallback.as_ref() {
                        return restore_params_fallback(o, f);
                    }
                }
                // the network alone did not fit: the families the stopped bench cut off still have their turn
                if !amp && repair.starts_with("network") && matches!(o.class.as_str(), "none" | "placeholder") {
                    let next = blocks_first("nport".into(), &mut blocks, &acc);
                    if next == "blocks" {
                        held = Some(o);
                        repair = next;
                        attempt += 1;
                        continue;
                    }
                }
                return or_held(o, held);
            }
            no => {
                let why = match &no {
                    AttemptRes::Crash => "crash: the worker process died before answering".to_string(),
                    AttemptRes::Hang => format!("hang: the worker did not answer within {watchdog} s and was killed"),
                    AttemptRes::NoRun => "no-run: no worker could take the job".to_string(),
                    AttemptRes::Out(_) => unreachable!(),
                };
                acc.push(Attempt { stage: "worker".into(), family: String::new(), err: None, limit: None, over_limit: false, why: short(&why) });
                retire(proc);
                let not_taken = matches!(no, AttemptRes::NoRun);
                if not_taken {
                    // nothing was learned about the model: the same attempt goes again
                    if no_run + 1 < MAX_NO_RUN {
                        no_run += 1;
                        continue;
                    }
                } else {
                    let next = if alone(&repair) {
                        next_repair(&GenericJob { attempt, repair: repair.clone(), ..job.clone() }, "multi", &why)
                    } else if attempt + 1 < max {
                        network_first(driver_repair(job, attempt, &repair), &mut network, &acc)
                    } else {
                        driver_repair(job, attempt, &repair)
                    };
                    let next = if amp { next } else { blocks_first(next, &mut blocks, &acc) };
                    if attempt + 1 < budget(max, network, blocks, late) {
                        repair = next;
                        attempt += 1;
                        continue;
                    }
                    // no family took the amplifier in time: the pins' loads are left
                    if repair == "family" {
                        repair = network_first("nport".into(), &mut network, &acc);
                        attempt += 1;
                        continue;
                    }
                    if let Some(next) = Some(()).filter(|_| !amp).and_then(|_| families_left(job, &mut blocks, &acc)).inspect(|_| late = true).or_else(|| model_only_repair(job, &repair)) {
                        repair = next;
                        attempt += 1;
                        continue;
                    }
                    // the worker died or hung on every attempt (the params benches under load): the
                    // families still get their turn on a fresh worker
                    if let Some(next) = family_only_repair(job, &repair, family_only_done) {
                        repair = next;
                        family_only_done += 1;
                        attempt += 1;
                        continue;
                    }
                }
                let mut o = GenericOut::base(job);
                o.class = "none".into();
                o.reason = format!("{why} after {} attempts", attempt + no_run + 1);
                o.attempts = acc;
                o.retries = attempt + no_run;
                // a job no worker ever took says nothing about the model: --resume tries it again
                o.no_verdict = not_taken;
                return match fallback.as_ref() {
                    Some(f) => restore_params_fallback(o, f),
                    None => or_held(o, held),
                };
            }
        }
    }
}

// -------------------------------------------------------------------------------------------------- outputs

fn load_store(out_dir: &Path) -> BTreeMap<String, GenericOut> {
    let mut m: BTreeMap<String, GenericOut> = BTreeMap::new();
    let jsonl = out_dir.join("records.jsonl");
    if let Ok(f) = std::fs::File::open(&jsonl) {
        for line in std::io::BufReader::new(f).lines() {
            let Ok(l) = line else { continue };
            if l.trim().is_empty() {
                continue;
            }
            if let Ok(o) = serde_json::from_str::<GenericOut>(&l) {
                if !o.id.is_empty() {
                    m.insert(o.id.clone(), o);
                }
            }
        }
    }
    if m.is_empty() {
        if let Ok(t) = std::fs::read_to_string(out_dir.join("records.json")) {
            if let Ok(v) = serde_json::from_str::<Value>(&t) {
                if let Some(recs) = v.get("records").and_then(|r| r.as_object()) {
                    for (id, r) in recs {
                        if let Ok(o) = serde_json::from_value::<GenericOut>(r.clone()) {
                            m.insert(id.clone(), o);
                        }
                    }
                }
            }
        }
    }
    m
}

fn append_record(f: &mut std::fs::File, o: &GenericOut) {
    if let Ok(line) = serde_json::to_string(o) {
        let _ = writeln!(f, "{line}");
        let _ = f.flush();
    }
}

fn stream_line(n: usize, total: usize, o: &GenericOut) -> String {
    let num = |v: Option<f64>| v.map(|x| format!("{x:.4}")).unwrap_or_else(|| "-".into());
    let family = if o.family.is_empty() { "-" } else { o.family.as_str() };
    let mut s = format!(
        "models generic: [{n}/{total}] id={} mpn={} kind={} class={} family={} err={} limit={} over_limit={} ms={} retries={}",
        o.id,
        o.mpn,
        o.kind,
        if o.class.is_empty() { "-" } else { o.class.as_str() },
        family,
        num(o.err),
        num(o.limit),
        o.over_limit as u8,
        o.ms,
        o.retries
    );
    if let Some(c) = o.cpu_s {
        s.push_str(&format!(" cpu={c:.1}s"));
    }
    if o.built_from_datasheet {
        s.push_str(" built_from_datasheet=1");
    }
    if !o.reason.is_empty() {
        s.push_str(&format!(" reason={}", short(&o.reason)));
    }
    s
}

/// Counts and error figures of the records in the store, as `<out>/_stats.json`.
pub fn stats(records: &BTreeMap<String, GenericOut>, ran: usize, retried: usize, no_verdict: usize, secs: f64) -> Value {
    let mut classes: BTreeMap<String, usize> = BTreeMap::new();
    let mut families: BTreeMap<String, usize> = BTreeMap::new();
    let mut kinds: BTreeMap<String, BTreeMap<String, usize>> = BTreeMap::new();
    let mut over = 0usize;
    let mut retried_records = 0usize;
    let mut built = 0usize;
    let mut ms: Vec<f64> = vec![];
    for o in records.values() {
        let c = if o.class.is_empty() { "unfinished".to_string() } else { o.class.clone() };
        *classes.entry(c.clone()).or_default() += 1;
        *families.entry(if o.family.is_empty() { "none".to_string() } else { o.family.clone() }).or_default() += 1;
        *kinds.entry(o.kind.clone()).or_default().entry(c).or_default() += 1;
        if o.over_limit {
            over += 1;
        }
        if o.retries > 0 {
            retried_records += 1;
        }
        if o.built_from_datasheet {
            built += 1;
        }
        ms.push(o.ms as f64);
    }
    let mean = if ms.is_empty() { 0.0 } else { ms.iter().sum::<f64>() / ms.len() as f64 };
    let non_part = records.values().filter(|o| o.class == "non-part").count();
    let live = records.values().filter(|o| matches!(o.class.as_str(), "exact" | "approx" | "equivalent" | "functional")).count();
    json!({
        "about": "bspice models generic: one automatic live-view run; see docs/MODELS.md",
        "generator": format!("generic/{GENERIC_VERSION}"),
        "count": records.len(),
        "live": live,
        "non_part": non_part,
        "classes": classes,
        "families": families,
        "kinds": kinds,
        "over_limit": over,
        "built_from_datasheet": built,
        "retried_records": retried_records,
        "no_verdict": no_verdict,
        "ms_mean": sig(mean),
        "run": { "models": ran, "retried": retried, "seconds": sig(secs) },
    })
}

fn write_outputs(out_dir: &Path, records: &BTreeMap<String, GenericOut>, ran: usize, retried: usize, no_verdict: usize, secs: f64) -> std::io::Result<()> {
    std::fs::create_dir_all(out_dir)?;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let recs: Map<String, Value> = records.iter().map(|(id, o)| (id.clone(), serde_json::to_value(o).unwrap_or(Value::Null))).collect();
    let doc = json!({
        "about": "Live-view automatic run records by catalog id: class, family, err, limit, over_limit, equiv (engine record), params (model-params record), nport (generic loading record), how (the short sentence the live view shows), detail (the full text of a datasheet record), reason, attempts, hash. bspice models generic; see docs/MODELS.md.",
        "generator": format!("generic/{GENERIC_VERSION}"),
        "generated": stamp,
        "count": records.len(),
        "records": recs,
    });
    std::fs::write(out_dir.join("records.json"), serde_json::to_string(&doc)?)?;
    std::fs::write(out_dir.join("_stats.json"), serde_json::to_string_pretty(&stats(records, ran, retried, no_verdict, secs))?)?;
    Ok(())
}

// -------------------------------------------------------------------------------------------------- command

pub const USAGE: &str = "bspice models generic [--all] [--out DIR] [--jobs N] [--resume] [--kind K|all] [--limit N]
                      [--ids FILE] [--mpn NAME] [--catalog DIR] [--timeout SECS] [--job-timeout SECS]
                      [--min-free-gb N] [--progress FILE] [--force]
        one automatic live-view run: every model through the params benches, the two-terminal equivalents and the
        multi-pin families in order. Per model: measure the vendor model, fit, measure the error, try the next
        template when the fit is over its limit, keep the best and flag it (`over_limit`); a crash, hang or job no
        worker took is retried with longer limits and the repair rules (converted text only, coarse convergence
        options, N-port fallback). One line per model is streamed to stdout and appended to <out>/records.jsonl;
        --resume continues after a kill and reruns only new or changed ids (content hash per record). New jobs are
        not started while the machine has under 6 GB free RAM (--min-free-gb, default 6). --all selects every catalog
        entry; without it only entries with no live record yet are run. Writes <out>/records.json and _stats.json
        (default <catalog>/model-generic).";

/// `bspice models generic`.
pub fn cmd(opts: &[(String, String)], flags: &[String]) -> i32 {
    let cat_dir = match opt(opts, &["catalog"]) {
        Some(d) => PathBuf::from(d),
        None => match Catalog::find_default() {
            Some(d) => d,
            None => {
                eprintln!("bspice models generic: pass --catalog <dir> (no ui/public/catalog above the working directory).");
                return 2;
            }
        },
    };
    let out = opt(opts, &["out"]).map(PathBuf::from).unwrap_or_else(|| cat_dir.join("model-generic"));
    let mut cfg = RunCfg { catalog: cat_dir, out, all: flag(opts, flags, "all"), resume: flag(opts, flags, "resume"), ..Default::default() };
    if let Some(j) = opt(opts, &["jobs", "j"]) {
        match j.parse::<usize>() {
            Ok(n) if n >= 1 => cfg.jobs = n,
            _ => {
                eprintln!("bspice models generic: --jobs must be a positive number, got `{j}`.");
                return 2;
            }
        }
    }
    if let Some(t) = opt(opts, &["timeout"]) {
        match t.parse::<u64>() {
            Ok(n) if n >= 1 => cfg.timeout = n,
            _ => {
                eprintln!("bspice models generic: --timeout must be a positive number of seconds, got `{t}`.");
                return 2;
            }
        }
    }
    if let Some(t) = opt(opts, &["job-timeout"]) {
        match t.parse::<u64>() {
            Ok(n) => cfg.job_timeout = n,
            _ => {
                eprintln!("bspice models generic: --job-timeout must be a number of seconds, got `{t}`.");
                return 2;
            }
        }
    }
    if let Some(g) = opt(opts, &["min-free-gb"]) {
        match g.parse::<f64>() {
            Ok(n) if n >= 0.0 && n.is_finite() => cfg.min_free_ram = (n * 1_073_741_824.0) as u64,
            _ => {
                eprintln!("bspice models generic: --min-free-gb must be a non-negative number, got `{g}`.");
                return 2;
            }
        }
    }
    if let Some(k) = opt(opts, &["kind", "k"]) {
        if k != "all" {
            cfg.kinds = Some(k.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect());
        }
    }
    if let Some(n) = opt(opts, &["limit", "n"]) {
        match n.parse::<usize>() {
            Ok(v) if v >= 1 => cfg.limit = Some(v),
            _ => {
                eprintln!("bspice models generic: --limit must be a positive number, got `{n}`.");
                return 2;
            }
        }
    }
    if let Some(f) = opt(opts, &["ids"]) {
        cfg.ids = Some(read_ids(Path::new(f)));
    }
    if let Some(m) = opt(opts, &["mpn"]) {
        cfg.mpn = Some(m.to_ascii_lowercase());
    }
    if let Some(p) = opt(opts, &["progress"]) {
        cfg.progress = Some(PathBuf::from(p));
    }
    let force = flag(opts, flags, "force");
    let code = run(&mut cfg, force);
    code
}

fn worker_command(cfg: &RunCfg) -> (PathBuf, Vec<String>) {
    if let Some((p, a)) = &cfg.worker {
        return (p.clone(), a.clone());
    }
    if let Some(p) = std::env::var_os("BSPICE_GENERIC_WORKER").map(PathBuf::from) {
        let args = std::env::var("BSPICE_GENERIC_WORKER_ARGS")
            .map(|s| s.split(',').filter(|x| !x.is_empty()).map(|x| x.to_string()).collect())
            .unwrap_or_else(|_| vec!["models".to_string(), "generic-worker".to_string()]);
        return (p, args);
    }
    match std::env::current_exe() {
        Ok(e) => (e, vec!["models".to_string(), "generic-worker".to_string()]),
        Err(_) => (PathBuf::from("bspice"), vec!["models".to_string(), "generic-worker".to_string()]),
    }
}

/// Run the automatic pass; returns the process exit code (0 finished, 1 catalog/output error, 2 usage).
pub fn run(cfg: &mut RunCfg, force: bool) -> i32 {
    let cat = match Catalog::open(&cfg.catalog) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("bspice models generic: {e}");
            return 1;
        }
    };
    let selected = match select(&cat, cfg) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("bspice models generic: {e}");
            return 1;
        }
    };
    let out_dir = cfg.out.clone();
    if let Err(e) = std::fs::create_dir_all(&out_dir) {
        eprintln!("bspice models generic: cannot create {}: {e}", out_dir.display());
        return 1;
    }
    // listed non-parts (helper blocks, thermal networks): never measured, never live, recorded as `non-part`
    let non_parts: BTreeMap<String, String> = crate::live_cover::load_non_parts(&cat.dir).unwrap_or_default();
    // --resume: keep the records already made and rerun only new/changed ids; without it the folder is rewritten
    let mut store: BTreeMap<String, GenericOut> = if cfg.resume { load_store(&out_dir) } else { BTreeMap::new() };
    // --resume with --force: rerun the selected entries even when their hash is unchanged
    let mut file_hashes: HashMap<PathBuf, u64> = HashMap::new();
    let mut jobs: VecDeque<GenericJob> = VecDeque::new();
    let mut direct: Vec<GenericOut> = vec![];
    let mut skipped = 0usize;
    for e in &selected {
        let Some(path) = cat.path_of(e) else {
            eprintln!("bspice models generic: no source root for {} (source `{}`); skipped", e.id, e.source);
            continue;
        };
        let hash = content_hash(e, &path, &mut file_hashes);
        let unchanged = store.get(&e.id).is_some_and(|r| r.hash == hash && !r.no_verdict && !r.class.is_empty());
        if cfg.resume && !force && unchanged {
            skipped += 1;
            continue;
        }
        if let Some(reason) = non_parts.get(&e.id) {
            // a listed non-part is never measured and never live: the record carries its reason
            direct.push(GenericOut { id: e.id.clone(), mpn: e.mpn.clone(), kind: e.kind.clone(), ty: e.ty.clone(), pins: e.pins.clone(), class: "non-part".into(), family: "non-part".into(), reason: reason.clone(), hash: hash.clone(), version: GENERIC_VERSION, ..Default::default() });
            continue;
        }
        jobs.push_back(GenericJob { id: e.id.clone(), mpn: e.mpn.clone(), kind: e.kind.clone(), ty: e.ty.clone(), path, line: e.line, pins: e.pins.clone(), hash, encrypted: e.encrypted, attempt: 0, repair: String::new(), timeout: cfg.timeout, skip_families: vec![], figures: None, limit: 0 });
    }
    let total = jobs.len() + direct.len();
    let t0 = Instant::now();
    eprintln!("models generic: {} selected, {} unchanged, {} to run with {} workers -> {}", selected.len(), skipped, total, cfg.jobs.max(1), out_dir.display());
    if total == 0 {
        if let Err(e) = write_outputs(&out_dir, &store, 0, 0, 0, 0.0) {
            eprintln!("bspice models generic: cannot write {}: {e}", out_dir.display());
            return 1;
        }
        let nd = store.values().filter(|r| r.no_verdict).count();
        println!("{}", serde_json::to_string_pretty(&stats(&store, 0, 0, nd, 0.0)).unwrap_or_default());
        return 0;
    }
    // the streamed line and the append go to records.jsonl as each model finishes
    let jsonl_path = out_dir.join("records.jsonl");
    if !cfg.resume {
        // a new run starts a new file: lines of an earlier selection must not come back on a later --resume
        let _ = std::fs::remove_file(&jsonl_path);
    }
    let mut jsonl = match std::fs::OpenOptions::new().create(true).append(true).open(&jsonl_path) {
        Ok(f) => Some(f),
        Err(e) => {
            eprintln!("bspice models generic: cannot write {}: {e}", jsonl_path.display());
            None
        }
    };
    let mut progress_file = cfg.progress.as_ref().and_then(|p| std::fs::OpenOptions::new().create(true).append(true).open(p).ok());
    let mut n = 0usize;
    let mut ran = 0usize;
    let mut retried = 0usize;
    let mut no_verdict = 0usize;
    // non-parts first: no worker, no bench
    for o in &direct {
        n += 1;
        ran += 1;
        let line = stream_line(n, total, o);
        println!("{line}");
        let _ = std::io::stdout().flush();
        if let Some(pf) = progress_file.as_mut() {
            let _ = writeln!(pf, "{line}");
            let _ = pf.flush();
        }
        store.insert(o.id.clone(), o.clone());
        if let Some(f) = jsonl.as_mut() {
            append_record(f, o);
        }
    }
    let queue = Arc::new(Mutex::new(jobs));
    let (exe, args) = worker_command(cfg);
    let (tx, rx) = channel::<(usize, GenericOut)>();
    let mut handles = vec![];
    let say_lock = Arc::new(Mutex::new(()));
    for _ in 0..cfg.jobs.max(1) {
        let q = queue.clone();
        let tx = tx.clone();
        let exe = exe.clone();
        let args = args.clone();
        let cfg = cfg.clone();
        let say_lock = say_lock.clone();
        handles.push(std::thread::spawn(move || {
            let mut proc: Option<WorkerProc> = None;
            loop {
                let Some(job) = crate::pool::lock(&q).pop_front() else { break };
                let say = |s: &str| {
                    let _g = say_lock.lock().unwrap_or_else(|e| e.into_inner());
                    println!("{s}");
                    let _ = std::io::stdout().flush();
                };
                let r = run_model(&job, &cfg, &exe, &args, &mut proc, &say);
                let _ = tx.send((0, r));
            }
            retire(&mut proc);
        }));
    }
    drop(tx);
    for (_, o) in rx {
        n += 1;
        ran += 1;
        if o.retries > 0 {
            retried += 1;
        }
        if o.no_verdict {
            no_verdict += 1;
        }
        let line = stream_line(n, total, &o);
        println!("{line}");
        let _ = std::io::stdout().flush();
        if let Some(pf) = progress_file.as_mut() {
            let _ = writeln!(pf, "{line}");
            let _ = pf.flush();
        }
        // a job no worker took says nothing about the model: a record made before stays
        if !(o.no_verdict && store.contains_key(&o.id)) {
            store.insert(o.id.clone(), o.clone());
        }
        if let Some(f) = jsonl.as_mut() {
            append_record(f, &o);
        }
        if n == total {
            break;
        }
    }
    drop(handles);
    let secs = t0.elapsed().as_secs_f64();
    if let Err(e) = write_outputs(&out_dir, &store, ran, retried, no_verdict, secs) {
        eprintln!("bspice models generic: cannot write {}: {e}", out_dir.display());
        return 1;
    }
    let all = stats(&store, ran, retried, no_verdict, secs);
    println!("{}", serde_json::to_string_pretty(&all).unwrap_or_default());
    if no_verdict > 0 {
        eprintln!("models generic: {no_verdict} of {total} models were not taken by a worker (no verdict); run again with --resume to retry them");
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A record's processor time counts work, not waiting, and is still readable after the worker ended.
    #[cfg(windows)]
    #[test]
    fn processor_time_counts_work_and_not_waiting() {
        use std::os::windows::process::CommandExt;
        let run = |cmd: &str| {
            let mut c = Command::new("cmd");
            c.raw_arg("/d /c ").raw_arg(cmd).stdin(Stdio::null()).stdout(Stdio::null()).creation_flags(0x0800_0000);
            let t0 = Instant::now();
            let mut c = c.spawn().unwrap();
            c.wait().unwrap();
            (crate::ng::child_cpu(&c).unwrap(), t0.elapsed().as_secs_f64())
        };
        let (idle, clock) = run("ping -n 2 127.0.0.1");
        let (busy, _) = run("for /l %i in (1,1,400000) do @rem");
        assert!(clock > 0.5 && idle < 0.5 * clock, "idle {idle} s of {clock} s");
        assert!(busy > idle && busy > 0.05, "busy {busy} s, idle {idle} s");
    }

    #[test]
    fn an_amplifier_gets_the_coarse_options_once() {
        let job = GenericJob { mpn: "OPA141".into(), kind: "opamp".into(), ty: "subckt".into(), ..Default::default() };
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert!(relax_left(&job, &s(&["", "converted", "nport"])));
        assert!(!relax_left(&job, &s(&["", "converted", "relax"])));
        assert!(!relax_left(&GenericJob { kind: "ldo".into(), ..job.clone() }, &s(&["", "converted"])));
        // LM386: the pin search used up two attempts, its families never ran
        let job = GenericJob { pins: s(&["G1", "INN", "INP", "DGND", "OUT", "VS", "BYPASS", "G8"]), ..job };
        assert_eq!(driver_repair(&job, 1, "converted"), "family");
        assert_eq!(driver_repair(&GenericJob { kind: "ldo".into(), ..job }, 1, "converted"), "nport");
    }

    #[test]
    fn an_amplifier_has_time_for_its_own_families() {
        // the follower probes and the pin search may take 45 s and 60 s before the network's first bench
        assert!(watchdog_secs(20, "opamp") >= 150 + 105 && watchdog_secs(20, "comparator") == watchdog_secs(20, "opamp"));
        assert_eq!(watchdog_secs(20, "diode"), 150);
    }

    #[test]
    fn the_ram_gate_holds_a_job_under_six_gb() {
        let six = (6.0 * 1_073_741_824.0) as u64;
        assert!(!ram_ok(Some(six - 1), six));
        assert!(!ram_ok(Some(5_000_000_000), six));
        assert!(ram_ok(Some(six), six));
        assert!(ram_ok(Some(9_000_000_000), six));
        assert!(ram_ok(None, six), "an unknown machine does not block the run");
    }

    #[test]
    fn the_memory_gate_waits_until_enough_is_free() {
        let six = (6.0 * 1_073_741_824.0) as u64;
        let mut seq = vec![Some(5_000_000_000), Some(5_500_000_000), Some(six + 1)].into_iter();
        let mut sleeps = 0;
        let mut said = vec![];
        let ok = wait_for_ram(six, "task-1", 0, || seq.next().unwrap_or(Some(9_000_000_000)), |_| sleeps += 1, |s| said.push(s.to_string()));
        assert!(ok);
        assert_eq!(sleeps, 2, "waits while under 6 GB, then goes");
        assert!(said.len() == 1 && said[0].contains("waiting for memory") && said[0].contains("task-1"), "{said:?}");
    }

    #[test]
    fn the_memory_gate_gives_up_at_its_limit() {
        let six = (6.0 * 1_073_741_824.0) as u64;
        let ok = wait_for_ram(six, "task-2", 1, || Some(1_000_000_000), |_| {}, |_| {});
        assert!(!ok);
    }

    #[test]
    fn a_record_hash_changes_with_the_file_or_the_entry() {
        let dir = std::env::temp_dir().join(format!("bs-generic-hash-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("m.lib");
        std::fs::write(&f, "* a\n.model D1 D(IS=1e-12)\n").unwrap();
        let e = |mpn: &str| Entry {
            id: "id1".into(),
            mpn: mpn.into(),
            kind: "diode".into(),
            manufacturer: None,
            dialect: String::new(),
            encrypted: false,
            pins: vec!["1".into(), "2".into()],
            file: "m.lib".into(),
            line: 2,
            description: String::new(),
            source: "raw".into(),
            ty: "model:D".into(),
            replaced_by: None,
            part: None,
        };
        let mut cache = HashMap::new();
        let h1 = content_hash(&e("D1"), &f, &mut cache);
        assert_eq!(h1, content_hash(&e("D1"), &f, &mut HashMap::new()), "the same input gives the same hash");
        assert_ne!(h1, content_hash(&e("D2"), &f, &mut cache), "a different part number changes it");
        std::fs::write(&f, "* a\n.model D1 D(IS=2e-12)\n").unwrap();
        let mut cache2 = HashMap::new();
        let h2 = content_hash(&e("D1"), &f, &mut cache2);
        assert_ne!(h1, h2, "changed file content changes the content hash");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn classes_follow_the_engine_record_type() {
        assert_eq!(class_of_equiv(&json!({"type": "cap"})), "equivalent");
        assert_eq!(class_of_equiv(&json!({"type": "nmos", "variant": "power"})), "equivalent");
        assert_eq!(class_of_equiv(&json!({"type": "igbt"})), "equivalent");
        assert_eq!(class_of_equiv(&json!({"type": "multi", "units": [{"type": "diode"}]})), "equivalent");
        assert_eq!(class_of_equiv(&json!({"type": "gate", "variant": "nand"})), "functional");
        assert_eq!(class_of_equiv(&json!({"type": "dff"})), "functional");
        assert_eq!(class_of_equiv(&json!({"type": "counter4"})), "functional");
        assert_eq!(class_of_equiv(&json!({"type": "timer"})), "functional");
        assert_eq!(class_of_equiv(&json!({"type": "multi", "units": [{"type": "gate"}, {"type": "gate"}]})), "functional");
        assert_eq!(class_of_equiv(&json!({"type": "nport"})), "placeholder");
        assert_eq!(class_of_equiv(&json!(null)), "none");
    }

    #[test]
    fn a_model_card_whose_params_benches_always_die_still_reaches_the_model_families() {
        let card = GenericJob { ty: "model:npn".into(), ..Default::default() };
        assert_eq!(model_only_repair(&card, "relax").as_deref(), Some("model"));
        assert_eq!(model_only_repair(&card, "converted").as_deref(), Some("model"));
        assert_eq!(model_only_repair(&card, "model").as_deref(), Some("model-converted"));
        assert_eq!(model_only_repair(&card, "model-converted"), None);
        let sub = GenericJob { ty: "subckt".into(), ..Default::default() };
        assert_eq!(model_only_repair(&sub, "nport"), None);
    }

    #[test]
    fn a_subcircuit_whose_params_benches_always_die_still_reaches_the_families() {
        let opamp = GenericJob { id: "u1".into(), mpn: "U1".into(), kind: "opamp".into(), ty: "subckt".into(), pins: vec!["INP".into(), "INN".into(), "OUT".into(), "VCC".into(), "GND".into()], ..Default::default() };
        // the last params attempt ran the converted text (or the coarse options / the N-port ladder had moved on):
        // the families start on the converted text, the same text the retry ladder had settled on
        assert_eq!(family_only_repair(&opamp, "converted", 0).as_deref(), Some("family-converted"));
        assert_eq!(family_only_repair(&opamp, "relax", 0).as_deref(), Some("family-converted"));
        assert_eq!(family_only_repair(&opamp, "nport", 0).as_deref(), Some("family-converted"));
        // a worker that hung on the raw text first: the families run on the raw text, then on the converted text
        assert_eq!(family_only_repair(&opamp, "", 0).as_deref(), Some("family"));
        // a family that left ngspice dead (the op-amp family: OPA818) asked for a second reading: the other text, with
        // that family left out (`skip_families`)
        assert_eq!(family_only_repair(&opamp, "family", 1).as_deref(), Some("family-converted"));
        assert_eq!(family_only_repair(&opamp, "family-converted", 1).as_deref(), Some("family"));
        // bounded: two family-only attempts
        assert_eq!(family_only_repair(&opamp, "family-converted", 2), None);
        // a two-terminal part gets its equivalent family; a model card is model_only_repair's part; a part with no
        // family stage gets none
        let two = GenericJob { pins: vec!["A".into(), "B".into()], ..opamp.clone() };
        assert_eq!(family_only_repair(&two, "converted", 0).as_deref(), Some("family-converted"));
        let card = GenericJob { ty: "model:D".into(), pins: vec![], ..opamp.clone() };
        assert_eq!(family_only_repair(&card, "converted", 0), None);
        let one = GenericJob { pins: vec!["A".into()], ..opamp.clone() };
        assert_eq!(family_only_repair(&one, "relax", 0), None);
    }

    #[test]
    fn the_circuit_check_goes_first_on_a_later_attempt() {
        let job = |attempt, repair: &str| GenericJob { attempt, repair: repair.into(), ..Default::default() };
        assert!(!circuit_first(&job(0, "")));
        assert!(circuit_first(&job(1, "")));
        // the params bench stopped ngspice on the first attempt
        assert!(circuit_first(&job(1, "relax")));
        // the raw text stopped ngspice on the first attempt; its families follow when the circuit runs out of time
        let converted = job(1, "converted");
        assert!(circuit_first(&converted));
        assert_eq!(next_repair(&converted, "multi", "regulator circuit: ngspice did not finish within 40 s."), "converted");
        assert_eq!(next_repair(&converted, "multi", "network dc: ngspice did not finish within 40 s."), "nport");
        for used in ["pins", "converted", "nport", "network"] {
            assert!(!circuit_first(&job(2, used)), "{used}");
        }
    }

    #[test]
    fn the_last_reading_of_an_amplifier_has_ngspices_own_steps() {
        let job = |attempt: u32, repair: &str| GenericJob { attempt, repair: repair.into(), kind: "opamp".into(), ..Default::default() };
        // the first attempt and the last reading alone
        assert!(!fixes_steps(&job(0, "")) && !fixes_steps(&job(2, OWN_STEPS)));
        for repair in ["", "converted", "relax", "blocks", "network-supplied"] {
            assert!(fixes_steps(&job(1, repair)), "{repair}");
        }
        // it is a reading of everything on the raw text
        assert!(!alone(OWN_STEPS) && !converted_text(&job(2, OWN_STEPS)));
    }

    #[test]
    fn a_regulator_filed_as_an_op_amp_is_measured_as_one() {
        let row = |t: &str| has_regulator_pins(&["*CCM    Thu May 20 9:42:15 1998".to_string(), "*".into(), t.into()], 5);
        assert!(row("*                  OUT ADJ GND SDN IN"));
        for other in ["* IN+ IN- V+ V- OUT", "* IN GND OUT EN NC", "* OUT ADJ GND IN"] {
            assert!(!row(other), "{other}");
        }
        let dir = std::env::temp_dir().join(format!("bs-generic-ldo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("r.lib");
        std::fs::write(&path, "* OUT ADJ GND SDN IN\n.SUBCKT LDO 1 2 3 4 5\nR1 1 5 1\n.ENDS\n").unwrap();
        let job = GenericJob { mpn: "LDO".into(), kind: "opamp".into(), path, line: 2, pins: (1..=5).map(|k| k.to_string()).collect(), ..Default::default() };
        assert_eq!((measured_kind(&job), measured_kind(&GenericJob { kind: "comparator".into(), ..job.clone() })), ("regulator", "comparator"));
        assert_eq!(measured_kind(&GenericJob { mpn: "TSX3XX".into(), ..job.clone() }), "comparator");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_amplifier_whose_open_pair_sweep_did_not_pass_is_compared_on_its_supplies() {
        use crate::equiv_multi::network::{HUNG_MODE, SUPPLIED_MODE};
        let at = |family: &str, over_limit: bool, why: &str| Attempt { stage: "family".into(), family: family.into(), err: None, limit: None, over_limit, why: why.into() };
        let o = |a: Vec<Attempt>| GenericOut { attempts: a, ..Default::default() };
        // CLC501, NJU7011: the sweep never finished. TSX3XX: no operating point. LT1101: a network over the limit
        assert_eq!(on_supplies(&o(vec![at("", false, "families: no-run: timeout (Ltpsa): network: network dc: > 80 s.")])), Some(HUNG_MODE));
        // LTC2053: its switches run on a clock
        assert_eq!(on_supplies(&o(vec![at("", false, "families: no-run: timeout (Ltpsa): network: network tran: ngspice did not finish within 20 s.")])), Some(HUNG_MODE));
        assert_eq!(on_supplies(&o(vec![at("", false, "network-run: network dc: Transient op failed, timestep too small")])), Some(SUPPLIED_MODE));
        assert_eq!(on_supplies(&o(vec![at("network", true, "over the limit: Measured on the vendor model.")])), Some(SUPPLIED_MODE));
        assert_eq!(on_supplies(&GenericOut { family: "network".into(), over_limit: true, ..Default::default() }), Some(SUPPLIED_MODE));
        // nothing about its pair sweep: not this bench
        assert_eq!(on_supplies(&o(vec![at("", false, "network-live: the live engine finds no operating point"), at("gainamp", true, "over the limit")])), None);
        assert_eq!(on_supplies(&o(vec![at("", false, "families: no-run: timeout (Ltpsa): opamp: > 80 s.")])), None);
    }

    #[test]
    fn the_retry_ladder_runs_the_same_check_first_then_converted_then_nport_or_relax() {
        let multi = GenericJob { id: "x".into(), mpn: "X".into(), kind: "other".into(), ty: "subckt".into(), path: PathBuf::new(), line: 0, pins: vec!["A".into(), "B".into(), "C".into()], hash: String::new(), encrypted: false, attempt: 0, repair: String::new(), timeout: 5, ..Default::default() };
        // the network runs alone once before the N-port, unless its own bench was the one that stopped ngspice
        let at = |why: &str| Attempt { stage: "family".into(), family: "families".into(), err: None, limit: None, over_limit: false, why: why.into() };
        let mut tried = false;
        assert_eq!(network_first("converted".into(), &mut tried, &[at("families: timeout (Ltpsa): comb roles: ngspice did not finish")]), "converted");
        assert_eq!(network_first("nport".into(), &mut tried, &[at("families: timeout (Native): comb roles: ngspice did not finish")]), "network");
        assert_eq!(network_first("nport".into(), &mut tried, &[at("crash")]), "nport", "once only");
        assert_eq!(network_first("nport".into(), &mut false, &[at("families: timeout (Native): network dc: ngspice did not finish")]), "network-ground");
        assert_eq!(network_first("nport".into(), &mut false, &[at("families: timeout (Native): network ac: ngspice did not finish")]), "nport");
        // the network check stopped ngspice: every family but the network runs once before the N-port
        let net = [at("families: no-run: timeout (Native): network dc: ngspice did not finish within 40 s.")];
        let mut tried = false;
        assert_eq!(blocks_first("converted".into(), &mut tried, &net), "converted");
        assert_eq!(blocks_first("nport".into(), &mut tried, &[at("families: no-run: load (Native): nport op: Undefined parameter")]), "nport", "a deck that does not load");
        assert_eq!(blocks_first("nport".into(), &mut false.clone(), &[at("families: no-run: timeout (Native): mos output: ngspice did not finish")]), "blocks");
        assert_eq!(blocks_first("nport".into(), &mut tried, &net), "blocks");
        assert_eq!(blocks_first("nport".into(), &mut tried, &net), "nport", "once only");
        // the bench of the part's kind stopped ngspice each time and no family saw the part
        let params = Attempt { stage: "params".into(), ..at("params: the raw text stopped ngspice") };
        let mut tried = false;
        assert_eq!(families_left(&multi, &mut tried, &[params.clone()]).as_deref(), Some("blocks"));
        assert_eq!(families_left(&multi, &mut tried, &[params.clone()]), None, "once only");
        assert_eq!(families_left(&multi, &mut false.clone(), &[params.clone(), net[0].clone()]).as_deref(), Some("blocks"), "the network check stopped them");
        assert_eq!(families_left(&multi, &mut false.clone(), &[params, at("families: no family fits")]), None, "the families had their turn");
        let mut j = multi.clone();
        for next in ["blocks-converted", "nport"] {
            j.repair = if next == "nport" { "blocks-converted".into() } else { "blocks".into() };
            assert_eq!(next_repair(&j, "multi", ""), next);
        }
        let model = GenericJob { ty: "model:D".into(), pins: vec![], ..multi.clone() };
        let two = GenericJob { pins: vec!["A".into(), "B".into()], ..multi.clone() };
        let at = |j: &GenericJob, attempt: u32, repair: &str| GenericJob { attempt, repair: repair.into(), ..j.clone() };
        let slow = "timeout (Ltpsa): ngspice did not finish within 5 s.";
        let died = "fatal (Ltpsa): ngspice cannot recover";
        // a first run that ran out of time goes again as it was
        for (j, stage) in [(&multi, "multi"), (&model, "params"), (&two, "equiv")] {
            assert_eq!(next_repair(j, stage, slow), "", "{stage}");
        }
        // a text that stops ngspice, and a second timeout, go on to the repairs
        assert_eq!(next_repair(&multi, "multi", died), "converted");
        assert_eq!(next_repair(&at(&multi, 1, ""), "multi", slow), "converted");
        assert_eq!(next_repair(&at(&multi, 2, "converted"), "multi", slow), "nport");
        // out of time twice in a circuit of its own: the part's own families decide, on the vendor's text
        for c in ["converter: ngspice did not finish within 40 s.", "regulator circuit: ngspice cannot recover", "driver circuit: ngspice cannot recover"] {
            assert_eq!(next_repair(&at(&multi, 1, ""), "multi", c), "pins");
            assert_eq!(next_repair(&at(&multi, 2, "pins"), "multi", c), "converted");
        }
        assert_eq!(next_repair(&model, "params", died), "relax");
        assert_eq!(next_repair(&at(&model, 2, "relax"), "params", slow), "converted");
        assert_eq!(next_repair(&two, "equiv", died), "converted");
        assert_eq!(next_repair(&at(&two, 2, "converted"), "equiv", slow), "");
        assert_eq!(raw_repair(&multi, "ngspice (op bench, raw text) failed fatally: ngspice did not finish within 5 s."), "");
        assert_eq!(raw_repair(&multi, "ngspice (op bench, raw text) failed fatally: ngspice cannot recover"), "converted");
        assert_eq!(raw_repair(&at(&multi, 1, ""), "ngspice did not finish within 10 s."), "converted");
        // the driver's own ladder when it saw the crash or hang itself
        for j in [&multi, &model, &two] {
            assert_eq!(driver_repair(j, 0, ""), "", "the first retry is the same check");
            assert_eq!(driver_repair(j, 1, ""), "converted");
        }
        assert_eq!(driver_repair(&multi, 2, "converted"), "nport");
        assert_eq!(driver_repair(&multi, 3, "nport"), "nport");
        assert_eq!(driver_repair(&model, 2, "converted"), "relax");
        assert_eq!(driver_repair(&two, 2, "converted"), "");
    }

    #[test]
    fn each_amplifier_family_that_stops_ngspice_twice_is_left_out() {
        let j = |attempt, skip: &[&str]| GenericJob { attempt, skip_families: skip.iter().map(|s| s.to_string()).collect(), ty: "subckt".into(), ..Default::default() };
        assert_eq!(family_to_skip(&j(0, &[]), Some("opamp")), None, "the first time gets a slower bench");
        assert_eq!(family_to_skip(&j(1, &[]), Some("opamp")), Some("opamp"));
        assert_eq!(family_to_skip(&j(2, &["opamp"]), Some("gainamp")), Some("gainamp"));
        assert_eq!(family_to_skip(&j(3, &["opamp", "gainamp"]), Some("gainamp")), None, "once each");
        assert_eq!(family_to_skip(&j(2, &[]), Some("network")), None, "the network is the last resort");
        let amp = |attempt, skip: &[&str]| GenericJob { kind: "opamp".into(), ..j(attempt, skip) };
        assert_eq!(family_to_skip(&amp(0, &[]), Some("network")), None);
        assert_eq!(family_to_skip(&amp(1, &[]), Some("network")), Some("network"), "its own families are left");
        assert_eq!(family_to_skip(&amp(2, &["network"]), Some("network")), None, "once");
    }

    #[test]
    fn a_datasheet_stand_in_counts_as_live_and_is_flagged() {
        // an encrypted vendor file is never opened: only the registered stand-in family decides the record
        let mut w = GenericWorker::new(vec![]);
        let job = |id: &str| GenericJob {
            id: id.into(),
            mpn: "X1".into(),
            kind: "logic".into(),
            ty: "subckt".into(),
            path: std::env::temp_dir().join(format!("bs-generic-never-read-{id}.lib")),
            line: 1,
            pins: vec!["A".into(), "B".into(), "Y".into()],
            hash: String::new(),
            encrypted: true,
            attempt: 0,
            repair: String::new(),
            timeout: 5,
            limit: 0,
            skip_families: vec![],
            figures: None,
        };
        let o = w.run(&job("datasheet-test:one"));
        assert_eq!(o.class, "functional", "the stand-in's own class: {} / {}", o.class, o.reason);
        assert!(o.built_from_datasheet, "flagged as built from datasheet");
        assert_eq!(o.family, "datasheet-test");
        assert_eq!((o.err, o.limit, o.over_limit), (Some(0.02), Some(0.05), false));
        assert!(o.equiv.is_some(), "the stand-in record is kept");
        assert!(o.attempts.iter().any(|a| a.stage == "datasheet"), "{:?}", o.attempts);
        assert!(o.reason.contains("encrypted") && o.reason.contains("stand-in"), "{}", o.reason);
        let o = w.run(&job("no-such-datasheet"));
        assert_eq!(o.class, "encrypted", "no stand-in: encrypted, not live");
        assert!(!o.built_from_datasheet);
        assert_eq!(o.family, "none");
        assert!(o.attempts.is_empty(), "nothing ran: {:?}", o.attempts);
        assert!(o.reason.contains("no datasheet stand-in"), "{}", o.reason);
    }

    /// An over-limit `params` fit as the device-class benches read it: `err` is the ratio to the limit and `max` the
    /// largest relative measurement error.
    fn over_limit_params_fit() -> StageFit {
        StageFit {
            class: "approx".into(),
            family: "params".into(),
            err: Some(4.3),
            limit: Some(1.0),
            over_limit: true,
            max: Some(0.43),
            how: "Largest error: gain-bandwidth 43.0 %.".into(),
            detail: "Over the limit: gain-bandwidth 43.0 % (4.3x the limit).".into(),
            params: Some(serde_json::json!({ "type": "opamp", "class": "approx" })),
            ..Default::default()
        }
    }

    fn is_flagged_fit(o: &GenericOut) {
        assert_eq!((o.class.as_str(), o.family.as_str(), o.err, o.limit, o.max), ("approx", "params", Some(4.3), Some(1.0), Some(0.43)), "{}", o.reason);
        assert!(o.over_limit, "a fit over its limit is never shown as within it");
        assert!(o.reason.starts_with("over the limit: ") && o.reason.contains("gain-bandwidth 43.0 %"), "{}", o.reason);
        assert!(o.params.is_some() && o.nport.is_none(), "the live view runs the fitted device");
    }

    #[test]
    fn an_over_limit_params_fit_stays_flagged_over_a_family_and_the_nport() {
        let family_over = StageFit { class: "equivalent".into(), family: "opamp".into(), err: Some(1.4), limit: Some(1.0), over_limit: true, how: "Measured on the vendor model.".into(), ..Default::default() };
        let nport = Some(("Measured on the vendor model at 5 V.".to_string(), "loading".to_string(), serde_json::json!({ "type": "nport" })));
        let mut w = GenericWorker::new(vec![]);
        let mut o = GenericOut::default();
        w.finish(&mut o, vec![over_limit_params_fit(), family_over], nport, None, vec!["families: no-run: timeout".into()], false);
        is_flagged_fit(&o);
        assert!(o.reason.contains("no-run: timeout"), "{}", o.reason);
    }

    #[test]
    fn a_relaxed_over_limit_fit_survives_a_clean_run_without_a_record() {
        let relaxed = over_limit_params_fit();
        let StageRes::Fit(kept) = clean_after_relaxed(Some(&relaxed), StageRes::None("params: no pin order switches".into())) else { panic!("the relaxed fit was lost") };
        assert!(kept.over_limit && kept.err == Some(4.3), "kept as it was measured");
        // a clean run that decides is used, and without a relaxed fit there is nothing to keep
        let clean = StageFit { err: Some(2.0), ..over_limit_params_fit() };
        assert!(matches!(clean_after_relaxed(Some(&relaxed), StageRes::Fit(clean)), StageRes::Fit(f) if f.err == Some(2.0)));
        assert!(matches!(clean_after_relaxed(None, StageRes::None(String::new())), StageRes::None(_)));
    }

    #[test]
    fn a_carried_fit_comes_back_when_the_retries_end_without_a_better_one() {
        let mut fallback = GenericOut { id: "id1".into(), mpn: "X1".into(), ..Default::default() };
        keep_params_fallback(&mut fallback, &over_limit_params_fit());
        let ended = GenericOut { id: "id1".into(), mpn: "X1".into(), class: "placeholder".into(), family: "nport".into(), nport: Some(serde_json::json!({ "type": "nport" })), reason: "no specific family fitted".into(), retries: 2, ..Default::default() };
        let restored = restore_params_fallback(ended, &fallback);
        is_flagged_fit(&restored);
        assert!(restored.reason.contains("no specific family fitted") && restored.retries == 2, "{}", restored.reason);
        // a better live record stays
        let live = GenericOut { class: "equivalent".into(), family: "network".into(), err: Some(0.0001), limit: Some(1.0), ..Default::default() };
        assert_eq!(restore_params_fallback(live, &fallback).family, "network");
    }

    #[test]
    fn a_streamed_line_has_the_class_and_the_error_or_the_reason() {
        let o = GenericOut { id: "a1".into(), mpn: "X1".into(), kind: "diode".into(), class: "none".into(), reason: "params: did not converge".into(), ms: 12, ..Default::default() };
        let l = stream_line(3, 50, &o);
        assert!(l.starts_with("models generic: [3/50] id=a1 mpn=X1 kind=diode class=none"), "{l}");
        assert!(l.contains("reason=params: did not converge"), "{l}");
        assert!(l.contains("err=- limit=- over_limit=0"), "{l}");
        let o = GenericOut { err: Some(0.012), limit: Some(0.01), over_limit: true, family: "network".into(), class: "placeholder".into(), ..o };
        let l = stream_line(4, 50, &o);
        assert!(l.contains("class=placeholder family=network err=0.0120 limit=0.0100 over_limit=1"), "{l}");
    }

    /// A SIMetrix-encrypted body in a file the catalog does not flag (Infineon CoolSiC 750 V G2): it takes the datasheet
    /// route like a flagged entry. It used to be read as a subcircuit without elements.
    #[test]
    fn an_unflagged_simetrix_body_takes_the_datasheet_route() {
        let d = std::env::temp_dir().join(format!("bs-smx-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let path = d.join("smx.lib");
        std::fs::write(&path, ".SUBCKT SMXFET drain gate source PARAMS: dvth={0}\n*\n?@@--START ENCRYPTION: \"SMX_AES \"\n?@@QUJD?##\n?@@--END ENCRYPTION: \"SMX_AES \", 1 lines, chksum 0\n*\n.ENDS\n").unwrap();
        let mut w = GenericWorker::new(vec![]);
        let job = |id: &str| GenericJob { id: id.into(), mpn: "SMXFET".into(), kind: "other".into(), ty: "subckt".into(), path: path.clone(), line: 1, pins: vec!["drain".into(), "gate".into(), "source".into()], timeout: 5, ..Default::default() };
        let o = w.run(&job("no-stand-in"));
        assert_eq!((o.class.as_str(), o.family.as_str()), ("encrypted", "none"), "{}", o.reason);
        let o = w.run(&job("datasheet-test:smx"));
        assert_eq!(o.class, "functional", "{}", o.reason);
        assert!(o.built_from_datasheet && o.reason.contains("stand-in"), "{}", o.reason);
        let _ = std::fs::remove_dir_all(&d);
    }
}
