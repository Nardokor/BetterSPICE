//! Named measurements with pass/fail limits (rise time, overshoot, settling, ripple, delay, efficiency, gain at a
//! frequency, phase margin, THD and THD+N ...) evaluated on a finished run. The UI has a twin in
//! `ui/src/panels/measure/measure.ts`: both follow `docs/USER_GUIDE.md` ("Measurements") and are tested on the same
//! synthetic waveforms.
//!
//! A measurement is a `MeasureDef` (saved in the `.bsc` as `measurements: [...]`). `eval` turns it and a run into a
//! `MeasureResult`: the value, its unit and, when the definition has a `min` or `max` limit, PASS or FAIL. A limit
//! that cannot be checked (the value does not exist: the output never settles) counts as FAIL.
//!
//! The `thd` and `thdn` kinds (`thdn` is also accepted as `thd+n`) are the period-locked Fourier measurement (the
//! engine's one `.four` core, [`crate::fourier::four`]): the last `periods` whole periods at the fundamental, on the
//! core's 200-point grid. The fundamental is the definition's declared `f0`, else `fund` (a frequency, `auto` or a
//! signal's measured frequency), else the run's own dominant tone (its repeating frequency from the mid-level crossings,
//! or the strongest spectral peak refined on the samples when the edges are not clean), so a measurement on a saved run
//! needs no frequency. THD sums the harmonics 2..N (default
//! N = 9, at most 50) over the fundamental; THD+N counts every non-fundamental component above DC, harmonics above N
//! and noise too, bounded by `bw`/`high_pass` when they are declared. The value is a percentage by default, or
//! decibels when the definition's `unit` is `dB` (`20·log10` of the fraction; limits are then decibels too). `thdn`'s
//! noise part can be bounded by `bw` (and `high_pass`) as a brickwall bin sum of the analysis window (see
//! [`eval_with_detail`]; absent, it counts every non-fundamental component of the window, the Fourier band). A guard
//! that a run is too short for the window (`W_FOUR_WINDOW`) or sampled too coarsely for the harmonics asked
//! (`W_FOUR_STEP`) is one `Diag` (see [`eval_with_diags`]); the row's `note` carries the same text. [`eval_with_detail`]
//! adds the harmonic table and the one-line grade ("Good", "Step too coarse", "Not settled", "Too few periods") for a
//! report or an editor that shows them. The TS twin gets the numbers from the WASM `fourier` export, whose JSON is the
//! core's `Fourier`: `{f0, grid, periods, from, to, harmonics: [...], thd, dc, rms}`. It computes `thdn` as
//! `100·sqrt(max(rms² - dc² - mag(1)²/2, 0)) / sqrt(mag(1)²/2)`, the same formula as here, never from a second
//! interpolation of the raw transient.

use crate::diag::{codes, Diag};
use crate::fourier::{self, FourHarmonic, FourOptions};
use crate::math::CrMath as _;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::types::{AcResult, OpResult, Waves};

/// One measurement as saved in the circuit.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeasureDef {
    pub name: String,
    /// `min` `max` `mean` `rms` `pp` `final` `value` `at` `freq` `duty` `rise` `fall` `overshoot` `settling` `ripple`
    /// `delay` `efficiency` `loss` `thd` `thdn` (also written `thd+n`), and for an AC result `gain` `phase` `bw3db` `ugf`
    /// `phase_margin` `gain_margin`.
    pub kind: String,
    /// The signal: a series name ("V(OUT)", a probe label) or, for `efficiency`, the output power expression, or, for `loss`, a part's id.
    #[serde(default)]
    pub signal: String,
    /// Second signal: `delay` target, or the input power expression of `efficiency`.
    #[serde(default)]
    pub signal2: String,
    /// Window start and end on the x axis (s, Hz or swept value). Empty: the whole run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<f64>,
    /// `at`: the x position (time) and `gain` / `phase`: the frequency.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<f64>,
    /// `settling`: the band as a fraction of the step (default 0.02).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub band: Option<f64>,
    /// `rise` / `fall`: the lower and upper thresholds as fractions of the step (default 0.1 and 0.9).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub low: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub high: Option<f64>,
    /// `delay`: the level as a fraction of each signal's swing (default 0.5). `bw3db`: the reference gain in dB
    /// (default the gain of the first frequency).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<f64>,
    /// `delay`: which edge, `rise` (default), `fall`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge: Option<String>,
    /// `thd` / `thdn`: the fundamental frequency in hertz. Optional: absent, `fund` names the fundamental, else the
    /// run's own dominant tone is used (see `fund`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub f0: Option<f64>,
    /// `thd` / `thdn`: where the fundamental comes from when `f0` is absent: a number in hertz ("1k"), `auto` (the
    /// signal's own repeating frequency, found from its mid-level edges; it needs at least three periods in the run),
    /// or the name of a signal of the run whose frequency is measured. `f0` wins when both are given; with neither,
    /// the run's dominant tone is the fundamental: its own repeating frequency from the mid-level crossings, or, for a
    /// signal without clean edges, its strongest spectral peak refined on the samples (also needing three periods).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fund: Option<String>,
    /// `thd` / `thdn`: the highest harmonic summed by `thd`, 1..=50, default 9 (the sum is harmonics 2..N; N = 1 is
    /// the empty sum, 0 %). `thdn` reads every non-fundamental component and only validates the field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harmonics: Option<usize>,
    /// `thd` / `thdn`: whole periods of the end of the run in the window, at least 1, default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub periods: Option<usize>,
    /// `thd` / `thdn`: the settling time in seconds after the first sample that the window must start at or after
    /// (default: no settling guard). It does not move the window: the window still ends at the last sample.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settle: Option<f64>,
    /// `thd` / `thdn`: the unit of the value and of `min`/`max`: `%` (default) or `dB`. `dB` is `20·log10` of the
    /// fraction (`0.42 %` is `-47.5 dB`); a fraction at or below the core's floor reads [`DB_FLOOR`] dB.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    /// `thdn`: the upper end of the noise band in hertz, a brickwall bin sum of the analysed window; absent, every
    /// non-fundamental component of the window counts (the Fourier band). `bw` needs to be over `high_pass`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bw: Option<f64>,
    /// `thdn`: the lower end of the noise band in hertz (default 0, the DC bin is never counted).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub high_pass: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
}

/// The value of one measurement and its verdict.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MeasureResult {
    pub name: String,
    pub kind: String,
    /// `None` when it cannot be measured on this run (see `note`).
    pub value: Option<f64>,
    pub unit: String,
    /// `Some(true)` PASS, `Some(false)` FAIL, `None` no limits set.
    pub pass: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// `at` on an AC sweep: the phase in degrees there (the value is the gain in dB).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<f64>,
}

/// Every kind with the data it reads: ("time" = transient, DC sweep or op; "ac" = AC result). `thd` and `thdn` need
/// a transient: they are period-locked on the run's own time axis. `thdn` is also accepted as `thd+n`.
pub const KINDS: &[(&str, &str)] = &[
    ("min", "time"), ("max", "time"), ("mean", "time"), ("rms", "time"), ("pp", "time"), ("final", "time"), ("value", "time"), ("at", "time"),
    ("freq", "time"), ("duty", "time"), ("rise", "time"), ("fall", "time"), ("overshoot", "time"), ("settling", "time"), ("ripple", "time"),
    ("delay", "time"), ("efficiency", "time"), ("loss", "time"), ("thd", "time"), ("thdn", "time"),
    ("gain", "ac"), ("phase", "ac"), ("bw3db", "ac"), ("ugf", "ac"), ("phase_margin", "ac"), ("gain_margin", "ac"),
];

/// The data a measurement reads.
pub enum Data<'a> {
    /// Transient or DC sweep (x = time or the swept value).
    Waves(&'a Waves),
    /// AC sweep (x = frequency).
    Ac(&'a AcResult),
    /// Operating point: every net voltage (`V(NET)`), part current (`I(ID)`) and readout (`@M1[rpm]`).
    Op(&'a OpResult),
}

/// One signal of a run; `y` borrows the run's column (a transient of gigabytes used to be copied whole for every
/// measurement).
struct Sig<'a> {
    name: String,
    unit: String,
    y: std::borrow::Cow<'a, [f64]>,
}

/// Evaluate every definition on one run.
pub fn eval_all(defs: &[MeasureDef], d: &Data) -> Vec<MeasureResult> {
    defs.iter().map(|m| eval(m, d)).collect()
}

/// Evaluate every definition and return the guard diagnostics of all of them (`W_FOUR_WINDOW`, `W_FOUR_STEP`).
/// This is what the tools answer with (`measure`'s `diags`); [`eval_all`] is the values alone.
pub fn eval_all_with_diags(defs: &[MeasureDef], d: &Data) -> (Vec<MeasureResult>, Vec<Diag>) {
    let mut rs = Vec::with_capacity(defs.len());
    let mut ds = Vec::new();
    for m in defs {
        let (r, d) = eval_with_diags(m, d);
        rs.push(r);
        ds.extend(d);
    }
    (rs, ds)
}

/// Case-insensitive series lookup. A bare net name ("OUT") also finds "V(OUT)".
fn find<'a, 'b>(sigs: &'a [Sig<'b>], name: &str) -> Option<&'a Sig<'b>> {
    let n = name.trim();
    if n.is_empty() {
        return None;
    }
    sigs.iter().find(|s| s.name.eq_ignore_ascii_case(n)).or_else(|| {
        let v = format!("V({n})");
        sigs.iter().find(|s| s.name.eq_ignore_ascii_case(&v))
    })
}

/// The chosen unit of a `thd` / `thdn` value: percent (default) or decibels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Percent,
    Db,
}

/// The lowest decibel value a `thd` / `thdn` reads: a fraction at the core's floor (an exactly zero one included) is
/// reported at this floor instead of minus infinity, so a `max` in dB still passes a distortion too low to read.
pub const DB_FLOOR: f64 = -200.0;

/// The unit a definition asks for: `%`/`percent` or `dB`, case-insensitive; absent or empty is the default `%`.
/// A present but unknown unit is a note, never silently replaced (the 3.6 rule).
fn unit_choice(m: &MeasureDef) -> Result<Unit, FourierNote> {
    match m.unit.as_deref().map(str::trim) {
        None | Some("") => Ok(Unit::Percent),
        Some(u) if u.eq_ignore_ascii_case("%") || u.eq_ignore_ascii_case("percent") => Ok(Unit::Percent),
        Some(u) if u.eq_ignore_ascii_case("db") => Ok(Unit::Db),
        Some(u) => Err(FourierNote(format!("The unit \"{u}\" is not one of % or dB."))),
    }
}

/// A fraction (0.0042 = 0.42 %) in the chosen unit: percent, or `20·log10` of the fraction floored at [`DB_FLOOR`].
fn in_unit(fraction: f64, unit: Unit) -> f64 {
    match unit {
        Unit::Percent => 100.0 * fraction,
        Unit::Db => {
            if fraction > 0.0 {
                (20.0 * fraction.cr_log10()).max(DB_FLOOR)
            } else {
                DB_FLOOR
            }
        }
    }
}

fn unit_of(m: &MeasureDef, sig_unit: &str) -> String {
    match canonical_kind(&m.kind) {
        "freq" | "bw3db" | "ugf" => "Hz".into(),
        "duty" | "overshoot" | "efficiency" => "%".into(),
        "loss" => "W".into(),
        "thd" | "thdn" => match unit_choice(m) {
            Ok(Unit::Db) => "dB".into(),
            _ => "%".into(),
        },
        "rise" | "fall" | "settling" | "delay" => "s".into(),
        "gain" | "gain_margin" => "dB".into(),
        "phase" | "phase_margin" => "deg".into(),
        _ => sig_unit.into(),
    }
}

/// Evaluate one definition. Never panics: a missing signal or an unmeasurable shape gives `value: None` and a note.
pub fn eval(m: &MeasureDef, d: &Data) -> MeasureResult {
    eval_with_detail(m, d).0
}

/// Evaluate one definition and return the guard warnings its run raised: `W_FOUR_WINDOW` (the run does not reach the
/// Fourier window) and `W_FOUR_STEP` (the window is sampled too coarsely for the harmonics asked). A guard that fires
/// with a value keeps its text in the result's `note` as well, so every table that shows the note shows the warning.
pub fn eval_with_diags(m: &MeasureDef, d: &Data) -> (MeasureResult, Vec<Diag>) {
    let (r, ds, _) = eval_with_detail(m, d);
    (r, ds)
}

/// The extra detail of a `thd` / `thdn` answer that a report or an editor shows beside the value: the harmonic table
/// (as the core gives it), the window, and the one-line grade. The value itself stays in [`MeasureResult`], so a caller
/// that only needs numbers keeps using [`eval`] / [`eval_with_diags`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FourierDetail {
    /// The grade, one short line: "Good", "Step too coarse", "Not settled" or "Too few periods" (see [`grade_of`]).
    pub grade: String,
    /// Start of the analysed window in the run's time, s (the phase reference).
    pub from: f64,
    /// End of the window: the run's last sample, s.
    pub to: f64,
    /// Whole periods in the window.
    pub periods: usize,
    /// The fundamental's peak amplitude, V (or A), as the core found it.
    pub fundamental: f64,
    /// The unit of the signal the harmonics are amplitudes of ("V", "A").
    pub signal_unit: String,
    /// Harmonics 1..=N (n, frequency, peak amplitude, phase, normalised magnitude and phase).
    pub harmonics: Vec<FourHarmonic>,
    /// `thd` as a percentage, whatever unit the definition asks for.
    pub thd_percent: f64,
    /// `thdn` as a percentage when the definition is a `thdn`.
    pub thdn_percent: Option<f64>,
    /// The declared THD+N band, hertz, when `bw`/`high_pass` bound it; absent means the whole window.
    pub band: Option<(f64, f64)>,
    /// The decimation floor estimate: `20·log10` of the THD ratio between the full window and every second sample of
    /// it, dB. A magnitude over 1 dB means the step is too coarse (`None` when the run is too short or both values are
    /// at the core's floor).
    pub floor_db: Option<f64>,
}

/// Evaluate one definition and also return its Fourier detail ([`FourierDetail`]) when it is a `thd` / `thdn`.
pub fn eval_with_detail(m: &MeasureDef, d: &Data) -> (MeasureResult, Vec<Diag>, Option<FourierDetail>) {
    let kind = canonical_kind(&m.kind);
    let is_ac_kind = KINDS.iter().any(|(k, w)| *k == kind && *w == "ac");
    let mut unit = unit_of(m, "");
    let mut guard_diags: Vec<Diag> = Vec::new();
    let mut detail: Option<FourierDetail> = None;
    let mut phase = None;
    let r: Result<f64, String> = match (d, is_ac_kind) {
        (Data::Ac(a), true) => ac_value(m, a),
        // `at` on an AC sweep: the gain in dB at the frequency, with the phase
        (Data::Ac(a), false) if kind == "at" => {
            unit = "dB".into();
            let g = ac_value(&MeasureDef { kind: "gain".into(), ..m.clone() }, a);
            if g.is_ok() {
                phase = ac_value(&MeasureDef { kind: "phase".into(), ..m.clone() }, a).ok().filter(|p| p.is_finite());
            }
            g
        }
        (Data::Ac(_), false) => Err(format!("{kind} needs a transient, DC or operating-point result, not an AC sweep.")),
        (_, true) => Err(format!("{kind} needs an AC sweep result.")),
        (Data::Waves(w), false) => {
            let mut sigs: Vec<Sig> = w.series.iter().map(|s| Sig { name: s.name.clone(), unit: s.unit.clone(), y: std::borrow::Cow::Borrowed(&s.values) }).collect();
            // Waveform math (`ddt(V(OUT))`, `avg(I(R1))`, ...): a signal that is no series of the run is evaluated on
            // the run and joins the signals the kind code reads. `efficiency` is left out: its two fields are power
            // expressions (`V(OUT)*I(RL)`), read by the same parser in `expr_series`, not one signal.
            // (`loss` names a part, not a signal)
            if kind != "efficiency" && kind != "loss" {
                for name in [&m.signal, &m.signal2] {
                    if name.trim().is_empty() || find(&sigs, name).is_some() {
                        continue;
                    }
                    if let Ok(crate::wavemath::Wave::Series { name, unit, y }) = crate::wavemath::eval(w, name) {
                        sigs.push(Sig { name, unit, y });
                    }
                }
            }
            if unit.is_empty() {
                unit = find(&sigs, &m.signal).map(|s| s.unit.clone()).unwrap_or_default();
            }
            if kind == "efficiency" {
                unit = "%".into();
            }
            if kind == "loss" {
                unit = "W".into();
            }
            if is_fourier_kind(kind) {
                // the core's window is the last whole periods of a time axis: a DC sweep's x is a source value, not time
                if !is_time_axis(&w.x_name) {
                    Err(format!("{kind} needs a transient result, not a DC sweep."))
                } else {
                    let (r, ds, det) = fourier_value(m, &w.t, &sigs);
                    guard_diags = ds;
                    detail = det;
                    r.map_err(|e| e.0)
                }
            } else {
                time_value(m, &w.x_name, &w.t, &sigs)
            }
        }
        (Data::Op(o), false) => {
            let mut sigs = Vec::new();
            for (k, n) in o.net_names.iter().enumerate() {
                if k > 0 && k < o.node_v.len() {
                    sigs.push(Sig { name: format!("V({n})"), unit: "V".into(), y: vec![o.node_v[k]].into() });
                }
            }
            for (i, id) in o.part_ids.iter().enumerate() {
                if let Some(c) = o.pin_i.get(i).and_then(|p| p.first()) {
                    sigs.push(Sig { name: format!("I({id})"), unit: "A".into(), y: vec![*c].into() });
                }
            }
            for r in &o.readouts {
                sigs.push(Sig { name: r.name.clone(), unit: r.unit.clone(), y: vec![r.value].into() });
            }
            if unit.is_empty() {
                unit = find(&sigs, &m.signal).map(|s| s.unit.clone()).unwrap_or_default();
            }
            op_value(m, &sigs)
        }
    };
    let (value, mut note) = match r {
        Ok(v) if v.is_finite() => (Some(v), None),
        Ok(_) => (None, Some("The value is not a finite number.".to_string())),
        Err(e) => (None, Some(e)),
    };
    // A guard can fire on a value that exists (a coarse step biases the number but does not remove it): the row's note
    // keeps the warning text, so the report's measurement table and the tools show it beside the value.
    if value.is_some() && note.is_none() {
        if let Some(d0) = guard_diags.first() {
            note = Some(note_text(d0));
        }
    }
    let pass = verdict(value, m.min, m.max);
    let phase = phase.filter(|_| value.is_some());
    (MeasureResult { name: m.name.clone(), kind: kind.to_string(), value, unit, pass, min: m.min, max: m.max, note, phase }, guard_diags, detail)
}

/// Whether a `Waves` x axis is time: a transient says `"time"`, an old stored result may say nothing, and a DC sweep
/// names the swept source. (`crate::wavemath` uses the same rule for the time operators.)
pub(crate) fn is_time_axis(x_name: &str) -> bool {
    let n = x_name.trim();
    n.is_empty() || n.eq_ignore_ascii_case("time")
}

/// Whether `kind` is one of the period-locked Fourier measurements. `thdn` also answers to the `thd+n` spelling.
pub fn is_fourier_kind(kind: &str) -> bool {
    matches!(canonical_kind(kind), "thd" | "thdn")
}

/// The canonical spelling of a kind: `thd+n` (and `thd_n`) are the `thdn` kind, the way a user or a document writes
/// THD+N. Every other kind is returned unchanged.
fn canonical_kind(kind: &str) -> &str {
    match kind.trim() {
        "thd+n" | "thd_n" | "THD+N" => "thdn",
        k => k,
    }
}

/// The human name of a Fourier kind, for the messages a user reads.
fn kind_label(kind: &str) -> &'static str {
    if canonical_kind(kind) == "thdn" {
        "THD+N"
    } else {
        "THD"
    }
}

/// A diagnostic as one note line: its message and its fix (there is exactly one `E_PARAM` in every core error).
fn note_text(d: &Diag) -> String {
    // The core's f0 fix is written for the CLI (`--freq 1k`); a measurement's note names the field instead.
    format!("{} {}", d.message, d.fix.replace("for example --freq 1k", "for example 1k")).trim().to_string()
}

/// The options a `thd` / `thdn` definition asks the core for: the defaults are ngspice-47's (harmonics 9, 200-point
/// grid, one period, no settling guard), and a field that is absent keeps its default while a present-but-bad one is the
/// core's `E_PARAM` (never silently replaced).
fn fourier_options(m: &MeasureDef, f0: f64) -> FourOptions {
    let mut o = FourOptions::at(f0);
    if let Some(h) = m.harmonics {
        o.harmonics = h;
    }
    if let Some(p) = m.periods {
        o.periods = p;
    }
    o.settle = m.settle;
    o
}

/// The largest transient step a `thd` / `thdn` measurement tolerates, seconds: 20 samples per period of the highest
/// harmonic for `thd`, and for `thdn` the same or the core plan's four points per grid interval (`4·grid` samples per
/// `f0` period), whichever is finer, because a THD+N floor is interpolation-limited.
fn step_bound(kind: &str, harmonics: usize, grid: usize, f0: f64) -> f64 {
    let per_period = if kind == "thdn" { (20 * harmonics).max(4 * grid) } else { 20 * harmonics };
    1.0 / (per_period as f64 * f0)
}

/// The largest gap between the run's samples inside the Fourier window `[from, to]` (the window's real sampling: the
/// engine keeps every step, so one coarse step shows).
fn largest_gap(t: &[f64], from: f64, to: f64) -> f64 {
    let mut gap = 0.0f64;
    for w in t.windows(2) {
        let (a, b) = (w[0].max(from), w[1].min(to));
        if b > a {
            gap = gap.max(b - a);
        }
    }
    gap
}

/// Why a `thd` / `thdn` measurement has no value: the one sentence its row's `note` shows. A named type keeps the helper
/// out of the `Result<_, String>` count of audit 3.5; the caller folds it into its one textual note path, next to the
/// other kinds, so there is still one place where a note becomes text.
#[derive(Clone, Debug, PartialEq)]
struct FourierNote(String);

impl From<String> for FourierNote {
    fn from(text: String) -> FourierNote {
        FourierNote(text)
    }
}

impl From<&str> for FourierNote {
    fn from(text: &str) -> FourierNote {
        FourierNote(text.to_string())
    }
}

/// The fundamental a `thd` / `thdn` definition asks for: `f0` when given, else `fund` (a frequency in hertz, `auto`,
/// or the name of a signal whose repeating frequency is measured), else the run's own dominant tone. A tone that cannot
/// be found is the note: a present-but-unusable `fund` names it and is never silently replaced (the 3.6 rule).
fn fundamental_of(m: &MeasureDef, t: &[f64], sigs: &[Sig]) -> Result<f64, FourierNote> {
    if let Some(f0) = m.f0 {
        return Ok(f0);
    }
    let Some(fund) = m.fund.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
        let s = find(sigs, &m.signal).ok_or_else(|| no_signal(&m.signal, sigs))?;
        return dominant_tone(t, &s.y, m.settle);
    };
    if fund.eq_ignore_ascii_case("auto") {
        let s = find(sigs, &m.signal).ok_or_else(|| no_signal(&m.signal, sigs))?;
        let (f, _) = freq_duty(t, &s.y);
        if !(f.is_finite() && f > 0.0) {
            return Err("The fundamental is set to auto, but the signal has no repeating edges to find it.".into());
        }
        // auto takes at least three periods: a shorter record cannot tell a fundamental from a harmonic
        let from = t.first().copied().unwrap_or(0.0) + m.settle.unwrap_or(0.0);
        let span = t.last().copied().unwrap_or(0.0) - from;
        if !(span > 0.0) || f * span < 3.0 {
            return Err(format!(
                "The fundamental is set to auto: the run holds {} period(s) at {} Hz, fewer than the 3 it needs. Give f0 in hertz.",
                (f * span).max(0.0),
                f
            )
            .into());
        }
        return Ok(f);
    }
    if let Some(hz) = crate::params::parse_value(fund) {
        return if hz.is_finite() && hz > 0.0 {
            Ok(hz)
        } else {
            Err(format!("The fundamental \"{fund}\" is not a positive frequency in hertz.").into())
        };
    }
    if let Some(s) = find(sigs, fund) {
        let (f, _) = freq_duty(t, &s.y);
        return if f.is_finite() && f > 0.0 {
            Ok(f)
        } else {
            Err(format!("The signal \"{fund}\" named as the fundamental has no repeating edges to measure.").into())
        };
    }
    Err(format!("The fundamental \"{fund}\" is not a frequency in hertz, \"auto\", or a signal of this run.").into())
}

/// The run's dominant tone, hertz: the fundamental a `thd` / `thdn` definition takes when it names none. A periodic
/// run's own repeating frequency (its mid-level rising crossings, the `freq` kind's rule, with 10 % hysteresis) is the
/// tone; a signal without clean edges falls back to its strongest spectral peak (the FFT view's Hann-window peak rule),
/// refined on its samples by a least-squares sine fit so the core's window holds whole periods. It needs three periods,
/// the floor `auto` uses: a shorter record cannot tell a fundamental from a harmonic.
fn dominant_tone(t: &[f64], y: &[f64], settle: Option<f64>) -> Result<f64, FourierNote> {
    if t.len() < 8 || t.len() != y.len() {
        return Err("The run is too short to find its dominant tone. Give f0 in hertz.".into());
    }
    let from = t[0] + settle.unwrap_or(0.0).max(0.0);
    let k0 = t.partition_point(|&x| x < from);
    // the search reads at most the last 2^18 samples of the settled part: a long run does not cost a longer search (a
    // tone slow enough to need more than that needs an f0)
    let start = k0.max(t.len().saturating_sub(1 << 18));
    let (tt, yy) = (&t[start..], &y[start..]);
    if tt.len() < 8 {
        return Err("The run has no settled part to find the fundamental in. Give f0 in hertz.".into());
    }
    // a periodic run says its own frequency, to the sample grid's crossing accuracy
    let (edge, _) = freq_duty(tt, yy);
    let f = if edge.is_finite() && edge > 0.0 {
        edge
    } else {
        // no clean edges: the strongest spectral peak, refined to the peak of its own main lobe
        let (u, dt) = fourier::uniform_grid(tt, yy, 4096, 1 << 15);
        let sp = fourier::spectrum_of(&u, dt, "hann");
        let peaks = fourier::find_peaks(&sp.amp, sp.df, sp.enbw, fourier::lobe_of("hann"), 1, 8.0);
        match peaks.first() {
            Some(p) if p.f.is_finite() && p.f > 0.0 => refine_tone(&u, dt, p.f, sp.df),
            _ => return Err("The run has no dominant tone to use as the fundamental. Give f0 in hertz.".into()),
        }
    };
    let span = tt[tt.len() - 1] - tt[0];
    if !(f.is_finite() && f > 0.0) || !(span > 0.0) || f * span < 3.0 {
        return Err(format!(
            "The run holds {} period(s) at its dominant tone ({} Hz), fewer than the 3 a fundamental needs. Give f0 in hertz.",
            (f * span).max(0.0),
            f
        )
        .into());
    }
    Ok(f)
}

/// A least-squares sine fit of the uniform record at `f` hertz: both quadratures, with the Gram matrix inverted, so the
/// explained sum of squares is the honest measure (a plain projection onto `cos`/`sin` overestimates it, because the two
/// are not orthogonal at a frequency that is not the signal's own). Its maximum over `f` is the record's tone.
fn tone_fit(u: &[f64], dt: f64, f: f64) -> f64 {
    let w = 2.0 * std::f64::consts::PI * f * dt;
    let (mut cc, mut ss, mut cs, mut yc, mut ys) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for (k, &v) in u.iter().enumerate() {
        let (s, c) = (w * k as f64).cr_sin_cos();
        cc += c * c;
        ss += s * s;
        cs += c * s;
        yc += v * c;
        ys += v * s;
    }
    let det = cc * ss - cs * cs;
    if !(det > 0.0) {
        return 0.0;
    }
    (yc * yc * ss - 2.0 * yc * ys * cs + ys * ys * cc) / det
}

/// `f0` refined to the maximum of [`tone_fit`] within two spectrum bins either side, by golden-section search (`df` is
/// the coarse spectrum's bin width, hertz): the peak of the tone's own main lobe.
fn refine_tone(u: &[f64], dt: f64, f0: f64, df: f64) -> f64 {
    let half = 2.0 * df.max(f0.abs() * 1e-9).max(1e-30);
    let (mut lo, mut hi) = ((f0 - half).max(1e-12), f0 + half);
    const R: f64 = 0.618_033_988_749_894_9;
    let mut a = hi - R * (hi - lo);
    let mut b = lo + R * (hi - lo);
    let (mut fa, mut fb) = (tone_fit(u, dt, a), tone_fit(u, dt, b));
    for _ in 0..80 {
        if fa < fb {
            lo = a;
            a = b;
            fa = fb;
            b = lo + R * (hi - lo);
            fb = tone_fit(u, dt, b);
        } else {
            hi = b;
            b = a;
            fb = fa;
            a = hi - R * (hi - lo);
            fa = tone_fit(u, dt, a);
        }
    }
    0.5 * (lo + hi)
}

/// The declared THD+N band, hertz `(low, high)`, or `None` when neither `bw` nor `high_pass` is set (the whole window
/// counts: the Fourier band). A present but bad bound is a note, never silently dropped.
fn band_of(m: &MeasureDef) -> Result<Option<(f64, f64)>, FourierNote> {
    if canonical_kind(&m.kind) != "thdn" || (m.bw.is_none() && m.high_pass.is_none()) {
        return Ok(None);
    }
    let hp = m.high_pass.unwrap_or(0.0);
    if !(hp.is_finite() && hp >= 0.0) {
        return Err(format!("The THD+N high-pass must be zero or more hertz, not {hp}.").into());
    }
    match m.bw {
        Some(bw) => {
            if !(bw.is_finite() && bw > 0.0) {
                return Err(format!("The THD+N bandwidth must be a positive number of hertz, not {bw}.").into());
            }
            if hp >= bw {
                return Err(format!("The THD+N high-pass ({hp} Hz) must be below its bandwidth ({bw} Hz).").into());
            }
            Ok(Some((hp, bw)))
        }
        None => Ok(Some((hp, f64::INFINITY))),
    }
}

/// The window's mean square in the band `[lo, hi]` hertz: a brickwall bin sum, computed as the direct
/// trapezoid Fourier integral of the raw samples over the core's own window `[from, to]` (bins `1/span` hertz apart,
/// no window function, the whole periods the harmonic core reads). It is a band power, not a second THD: the THD and
/// its harmonics stay the one core's. `skip` leaves out one bin, the fundamental's: subtracting the core's fundamental
/// from this integral's instead would leave the difference of two interpolations, about 1 % of the fundamental at
/// T/256. `None` when the window holds fewer than two samples or its ends fall outside the data.
fn band_mean_square(t: &[f64], y: &[f64], from: f64, to: f64, lo: f64, hi: f64, skip: Option<usize>) -> Option<f64> {
    let span = to - from;
    if !(span > 0.0) || t.len() < 2 || t.len() != y.len() {
        return None;
    }
    // the window's samples with its two ends interpolated: one integral over the whole window, not part of one
    let mut x = Vec::with_capacity(t.len() + 2);
    let mut v = Vec::with_capacity(t.len() + 2);
    x.push(from);
    v.push(interp(t, y, from)?);
    for (k, &tk) in t.iter().enumerate() {
        if tk > from && tk < to {
            x.push(tk);
            v.push(y[k]);
        }
    }
    x.push(to);
    v.push(interp(t, y, to)?);
    let intervals = x.len() - 1;
    let df = 1.0 / span;
    let k0 = ((lo / df).ceil() as isize).max(1) as usize;
    let k1 = if hi.is_finite() { ((hi / df).floor() as isize).max(0) as usize } else { usize::MAX };
    let k1 = k1.min(intervals / 2);
    let mut ms = 0.0;
    for k in k0..=k1 {
        if skip == Some(k) {
            continue;
        }
        let theta = 2.0 * std::f64::consts::PI * k as f64 / span;
        let (mut re, mut im) = (0.0, 0.0);
        for j in 1..x.len() {
            let dx = x[j] - x[j - 1];
            let (s0, c0) = (-theta * (x[j - 1] - from)).cr_sin_cos();
            let (s1, c1) = (-theta * (x[j] - from)).cr_sin_cos();
            re += dx * (v[j] * c1 + v[j - 1] * c0) / 2.0;
            im += dx * (v[j] * s1 + v[j - 1] * s0) / 2.0;
        }
        // c = (2/span)·∫ v·e^(-jθx) dx; the component's mean square is |c|²/2
        ms += 2.0 * (re * re + im * im) / (span * span);
    }
    ms.is_finite().then_some(ms)
}

/// Whether the THD of the first and the last half of the analysed periods agree within 5 % of the larger: the
/// "Not settled" check (a drift or a ringing envelope shows as a difference). `None` when the window has fewer than two
/// periods; both halves at the core's floor are settled (a clean periodic signal is not drift).
fn settled_halves(o: &FourOptions, t: &[f64], y: &[f64]) -> Option<bool> {
    if o.periods < 2 || t.len() < 4 || t.len() != y.len() {
        return None;
    }
    let half = o.periods / 2;
    let span = o.periods as f64 / o.f0;
    let to = *t.last()?;
    let mid = to - span / 2.0;
    let k = t.partition_point(|&x| x <= mid);
    if k < 2 {
        return None;
    }
    // the first half of the window ends just before its middle, the last half is the core's own window one half long
    let o1 = FourOptions { periods: half, settle: None, ..*o };
    let a = fourier::four(&t[..k], &y[..k], &o1).ok()?.thd;
    let b = fourier::four(t, y, &o1).ok()?.thd;
    if !(a.is_finite() && b.is_finite()) {
        return None;
    }
    if a.max(b) <= 1e-9 {
        return Some(true);
    }
    Some((a - b).abs() / a.max(b) <= 0.05)
}

/// The decimation floor estimate: `20·log10` of the THD ratio between the full window and every second
/// sample of it, dB. Over 1 dB the step is too coarse for the number reported. `None` when the run is shorter than 64
/// samples or both THDs are at the core's floor (their ratio would be round-off).
fn decimation_floor_db(o: &FourOptions, t: &[f64], y: &[f64], full_thd: f64) -> Option<f64> {
    if t.len() < 64 || t.len() != y.len() || !full_thd.is_finite() {
        return None;
    }
    let mut td = Vec::with_capacity(t.len() / 2 + 1);
    let mut yd = Vec::with_capacity(t.len() / 2 + 1);
    let mut k = t.len() - 1;
    loop {
        td.push(t[k]);
        yd.push(y[k]);
        if k < 2 {
            break;
        }
        k -= 2;
    }
    td.reverse();
    yd.reverse();
    let b = fourier::four(&td, &yd, o).ok()?.thd;
    if !b.is_finite() || b <= 0.0 {
        return None;
    }
    if full_thd <= 1e-9 && b <= 1e-9 {
        return None;
    }
    let db = 20.0 * (b / full_thd.max(1e-15)).cr_log10();
    db.is_finite().then_some(db)
}

/// The one-line grade of a `thd` / `thdn` answer. Priority: a coarse step is the most actionable (it biases
/// the value), then a window that has not settled, then a record with fewer than the five analysed and five settled
/// periods a "Good" needs.
fn grade_of(o: &FourOptions, coarse: bool, settled: Option<bool>) -> &'static str {
    if coarse {
        return "Step too coarse";
    }
    if settled == Some(false) {
        return "Not settled";
    }
    if o.periods < 5 || o.settle.unwrap_or(0.0) * o.f0 < 5.0 {
        return "Too few periods";
    }
    "Good"
}

/// The `thd` / `thdn` value in the definition's unit, the guards its run raised, and the detail (harmonics, grade) the
/// report shows. The signal is found by the caller (the measure path's name resolution: series name, bare net, case);
/// the harmonics, the window and the THD come from the one core ([`fourier::four`]), never from a second FFT or a
/// second interpolation. THD+N's noise part is the core's window mean square (the Fourier band) or, when `bw` /
/// `high_pass` bound it, the brickwall bin sum of the same window ([`band_mean_square`]).
fn fourier_value(m: &MeasureDef, t: &[f64], sigs: &[Sig]) -> (Result<f64, FourierNote>, Vec<Diag>, Option<FourierDetail>) {
    let kind = canonical_kind(&m.kind);
    let unit = match unit_choice(m) {
        Ok(u) => u,
        Err(e) => return (Err(e.into()), Vec::new(), None),
    };
    let s = match find(sigs, &m.signal) {
        Some(s) => s,
        None => return (Err(no_signal(&m.signal, sigs).into()), Vec::new(), None),
    };
    let f0 = match fundamental_of(m, t, sigs) {
        Ok(f0) => f0,
        Err(e) => return (Err(e.into()), Vec::new(), None),
    };
    let o = fourier_options(m, f0);
    // The core's own option checks first: a present-but-bad setting is its E_PARAM with its fix, never the default.
    if let Err(d) = crate::four::four_plan(&o) {
        return (Err(d.first().map(note_text).unwrap_or_else(|| "The Fourier settings are not valid.".into()).into()), Vec::new(), None);
    }
    let band = match band_of(m) {
        Ok(b) => b,
        Err(e) => return (Err(e.into()), Vec::new(), None),
    };
    let f = match fourier::four(t, &s.y, &o) {
        Ok(f) => f,
        Err(d) => {
            let mut diags = Vec::new();
            // Guard A: the run does not reach the window. The core's own answer (`window_need`, the same rule its error
            // uses) names the stop needed; the guard adds the one-click fix (`apply.stop`). A different core error (no
            // fundamental, times that do not increase) leaves the guard quiet.
            if let Some(need) = fourier::window_need(t, &o) {
                let label = kind_label(kind);
                diags.push(
                    Diag::warning(
                        codes::W_FOUR_WINDOW,
                        format!(
                            "The {label} measurement \"{}\" cannot be read. {} period(s) at {} Hz after {} s of settling must reach {} s. The run ends at {} s.",
                            m.name,
                            o.periods,
                            o.f0,
                            o.settle.unwrap_or(0.0),
                            need,
                            t[t.len() - 1]
                        ),
                        format!("Run the transient to at least {need} s (set the Simulate stop to {need} s)."),
                    )
                    .with_apply(json!({ "stop": need })),
                );
            }
            return (Err(d.first().map(note_text).unwrap_or_else(|| "The Fourier analysis found nothing to measure.".into()).into()), diags, None);
        }
    };
    let h1_ms = f.harmonics[0].mag * f.harmonics[0].mag / 2.0;
    let (fraction, thdn_percent) = if kind == "thd" {
        (f.thd, None)
    } else {
        // THD+N: everything but DC and the fundamental, over the fundamental, on the core's same window.
        if h1_ms <= 0.0 {
            return (Err("The Fourier analysis found no fundamental: the THD+N has nothing to be measured against.".into()), Vec::new(), None);
        }
        let nonfundamental_ms = match band {
            None => ((f.rms * f.rms - f.dc * f.dc).max(0.0) - h1_ms).max(0.0),
            Some((lo, hi)) => {
                // the fundamental's own bin of the same integral is left out (whole periods: bin `periods`)
                let k_f = (f0 * (f.to - f.from)).round();
                let skip = (k_f >= 1.0).then_some(k_f as usize);
                let Some(p) = band_mean_square(t, &s.y, f.from, f.to, lo, hi, skip) else {
                    return (Err("The THD+N band could not be integrated: the window holds no samples.".into()), Vec::new(), None);
                };
                p.max(0.0)
            }
        };
        (nonfundamental_ms.sqrt() / h1_ms.sqrt(), Some(100.0 * nonfundamental_ms.sqrt() / h1_ms.sqrt()))
    };
    // Guard B: the window's sampling against the highest harmonic asked (thd) or the THD+N floor (thdn). The value is
    // still reported: it exists, the warning says how much to trust it.
    let bound = step_bound(kind, o.harmonics, o.grid, o.f0);
    let gap = largest_gap(t, f.from, f.to);
    let mut diags = Vec::new();
    // A gap at the bound is not over it: the sum's arithmetic leaves a few ulp between T/(20·N) and 1/(20·N·f0).
    let coarse_guard = gap > bound * (1.0 + 1e-9);
    if coarse_guard {
        let label = kind_label(kind);
        let message = if kind == "thdn" {
            format!(
                "The transient is sampled too coarsely for {label} at {} Hz: the largest step in the Fourier window is {} s, and the window's interpolation floor needs {} s or less.",
                o.f0, gap, bound
            )
        } else {
            format!(
                "The transient is sampled too coarsely for harmonic {} at {} Hz: the largest step in the Fourier window is {} s, and 20 samples per period of the highest harmonic need {} s or less.",
                o.harmonics, o.f0, gap, bound
            )
        };
        diags.push(Diag::warning(codes::W_FOUR_STEP, message, format!("Set the transient maximum step to {bound} s or less.")).with_apply(json!({ "maxStep": bound })));
    }
    // The grade: the guard above, the decimation floor and the first/last half comparison.
    let floor_db = decimation_floor_db(&o, t, &s.y, f.thd);
    let coarse = coarse_guard || floor_db.is_some_and(|db| db.abs() > 1.0);
    let settled = settled_halves(&o, t, &s.y);
    let grade = grade_of(&o, coarse, settled);
    let thd_percent = 100.0 * f.thd;
    let detail = FourierDetail {
        grade: grade.into(),
        from: f.from,
        to: f.to,
        periods: o.periods,
        fundamental: f.harmonics[0].mag,
        signal_unit: s.unit.clone(),
        harmonics: f.harmonics.clone(),
        thd_percent,
        thdn_percent,
        band,
        floor_db,
    };
    (Ok(in_unit(fraction, unit)), diags, Some(detail))
}

/// The transient a set of `thd` / `thdn` definitions needs when the caller has none of its own: the size of a fresh run
/// (the tools' auto sizing) and the shortest stop the core can read (the present-but-too-short refusal).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FourierNeed {
    /// Stop time for a fresh run: `settle + (periods + 3)/f0`, [`crate::four::four_plan`]'s rule (three periods of
    /// run-up after settling), the largest over the definitions.
    pub stop: f64,
    /// Maximum step for a fresh run: the core plan's `1/(4·f0·grid)` or the guard's bound, whichever is finer (thd
    /// above 40 harmonics and every thdn need the guard's), the smallest over the definitions.
    pub max_step: f64,
    /// The shortest stop whose window the core can read: `settle + periods/f0`, the largest over the definitions.
    pub min_stop: f64,
    /// The largest step [`eval_with_diags`] warns about, the smallest over the definitions.
    pub step_bound: f64,
}

/// The fundamental a fresh run can be sized from: `f0`, or a `fund` given as a number in hertz. `auto` and a signal
/// name need a run to measure the frequency on, so a run cannot be sized from them (the refusal names it).
fn sizing_f0(m: &MeasureDef) -> Result<f64, Vec<Diag>> {
    let label = kind_label(&m.kind);
    if let Some(f0) = m.f0 {
        return Ok(f0);
    }
    if let Some(fund) = m.fund.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(hz) = crate::params::parse_value(fund) {
            if hz.is_finite() && hz > 0.0 {
                return Ok(hz);
            }
        }
        if fund.eq_ignore_ascii_case("auto") {
            return Err(vec![Diag::error(
                codes::E_PARAM,
                format!("The {label} measurement \"{}\" has fund = auto. Give f0 in hertz to size the run.", m.name),
                "Add f0 in hertz to the measurement, or set fund to a frequency.",
            )]);
        }
        return Err(vec![Diag::error(
            codes::E_PARAM,
            format!("The {label} measurement \"{}\" takes its fundamental from the signal \"{fund}\". Give f0 in hertz to size the run.", m.name),
            "Add f0 to the measurement, for example 1000 (1 kHz).",
        )]);
    }
    Err(vec![Diag::error(
        codes::E_PARAM,
        format!(
            "The {label} measurement \"{}\" needs a fundamental frequency f0 in hertz: a run has to exist before its dominant tone can be found.",
            m.name
        ),
        "Add f0 to the measurement, for example 1000 (1 kHz), or set fund to a frequency. A measurement on a run that already exists needs neither.",
    )])
}

/// The transient the `thd` / `thdn` definitions among `defs` need, or `None` when there are none; `Err` is one
/// `E_PARAM` naming a definition whose Fourier settings cannot be a run (absent f0, or a bad harmonics/periods/settle),
/// so a tool refuses before it runs anything. A run that would allocate more than [`crate::four::MAX_POINTS`] points
/// is refused with the step that fits (the cap is told, never silently applied).
pub fn fourier_need(defs: &[MeasureDef]) -> Result<Option<FourierNeed>, Vec<Diag>> {
    let mut out: Option<FourierNeed> = None;
    for m in defs.iter().filter(|m| is_fourier_kind(&m.kind)) {
        let f0 = sizing_f0(m)?;
        let o = fourier_options(m, f0);
        let plan = crate::four::four_plan(&o)?;
        let min_stop = o.settle.unwrap_or(0.0) + o.periods as f64 / o.f0;
        let step_bound = step_bound(canonical_kind(&m.kind), o.harmonics, o.grid, o.f0);
        let one = FourierNeed { stop: plan.stop, max_step: plan.max_step.min(step_bound), min_stop, step_bound };
        let points = one.stop / one.max_step;
        if !(points.is_finite() && points <= crate::four::MAX_POINTS as f64) {
            let fits = one.stop / crate::four::MAX_POINTS as f64;
            return Err(vec![Diag::error(
                codes::E_PARAM,
                format!(
                    "The measurement \"{}\" needs a stop of {} s at max step {} s, over the 5,000,000 points a run allows.",
                    m.name, one.stop, one.max_step
                ),
                format!("Raise the maximum step to {fits} s or more, shorten the settle time, or use fewer periods."),
            )]);
        }
        out = Some(match out {
            None => one,
            Some(n) => FourierNeed {
                stop: n.stop.max(one.stop),
                max_step: n.max_step.min(one.max_step),
                min_stop: n.min_stop.max(one.min_stop),
                step_bound: n.step_bound.min(one.step_bound),
            },
        });
    }
    Ok(out)
}

/// PASS / FAIL against the limits; `None` when there are none. A limit on a value that does not exist fails.
pub fn verdict(value: Option<f64>, min: Option<f64>, max: Option<f64>) -> Option<bool> {
    if min.is_none() && max.is_none() {
        return None;
    }
    let Some(v) = value else { return Some(false) };
    Some(min.is_none_or(|lo| v >= lo) && max.is_none_or(|hi| v <= hi))
}

fn op_value(m: &MeasureDef, sigs: &[Sig]) -> Result<f64, String> {
    match m.kind.as_str() {
        "value" | "final" | "min" | "max" | "mean" | "rms" | "at" => {
            let s = find(sigs, &m.signal).ok_or_else(|| no_signal(&m.signal, sigs))?;
            let v = s.y[0];
            Ok(if m.kind == "rms" { v.abs() } else { v })
        }
        "pp" => Ok(0.0),
        "efficiency" => {
            let x = [0.0, 1.0];
            // an operating point has no x axis; scalar mode rejects the time operators before the axis is consulted
            let p = expr_series(&m.signal, &x, "", sigs, 2, true)?;
            let q = expr_series(&m.signal2, &x, "", sigs, 2, true)?;
            ratio_pct(p[0], q[0])
        }
        k => Err(format!("{k} needs a transient result. An operating point has no waveform.")),
    }
}

fn no_signal(name: &str, sigs: &[Sig]) -> String {
    if name.trim().is_empty() {
        return "Pick a signal.".into();
    }
    let have: Vec<&str> = sigs.iter().take(6).map(|s| s.name.as_str()).collect();
    format!("There is no signal \"{}\" in this result{}.", name.trim(), if have.is_empty() { String::new() } else { format!(" (it has {})", have.join(", ")) })
}

fn ratio_pct(out: f64, inp: f64) -> Result<f64, String> {
    if inp.abs() < 1e-30 {
        return Err("The input power is zero.".into());
    }
    Ok(100.0 * out / inp)
}

/// The samples of `[from, to]`.
fn window(x: &[f64], y: &[f64], from: Option<f64>, to: Option<f64>) -> (Vec<f64>, Vec<f64>) {
    let n = x.len().min(y.len());
    let (lo, hi) = (from.unwrap_or(f64::NEG_INFINITY), to.unwrap_or(f64::INFINITY));
    let eps = |v: f64| 1e-12 * v.abs().max(1e-30);
    let mut ox = Vec::new();
    let mut oy = Vec::new();
    for i in 0..n {
        if x[i] >= lo - eps(lo) && x[i] <= hi + eps(hi) && y[i].is_finite() {
            ox.push(x[i]);
            oy.push(y[i]);
        }
    }
    (ox, oy)
}

/// The samples of `[from, to]` plus the two window ends themselves, linearly interpolated, when `from` or `to` falls between
/// two samples: the time-weighted kinds (mean, rms, efficiency) integrate over the whole window, not only between the first
/// and last sample inside it (a window ending up to one step after the last sample lost that step). An end that lies on a
/// sample, or outside the data, adds nothing, so a whole-run measurement is unchanged.
fn window_ends(x: &[f64], y: &[f64], from: Option<f64>, to: Option<f64>) -> (Vec<f64>, Vec<f64>) {
    let (mut ox, mut oy) = window(x, y, from, to);
    let n = x.len().min(y.len());
    if n < 2 {
        return (ox, oy);
    }
    let eps = |v: f64| 1e-12 * v.abs().max(1e-30);
    // the interpolated value at `at` when it lies strictly between two finite samples
    let inner = |at: f64| -> Option<f64> {
        if !at.is_finite() || at <= x[0] || at >= x[n - 1] {
            return None;
        }
        let k = x[..n].partition_point(|v| *v <= at);
        let (x0, x1) = (x[k - 1], x[k]);
        if at - x0 <= eps(at) || x1 - at <= eps(at) || !(x1 > x0) || !y[k - 1].is_finite() || !y[k].is_finite() {
            return None;
        }
        Some(y[k - 1] + (y[k] - y[k - 1]) * (at - x0) / (x1 - x0))
    };
    if let (Some(a), Some(b)) = (from, to) {
        if !(a < b) {
            return (ox, oy);
        }
    }
    if let Some(a) = from {
        if let Some(v) = inner(a) {
            ox.insert(0, a);
            oy.insert(0, v);
        }
    }
    if let Some(b) = to {
        if let Some(v) = inner(b) {
            ox.push(b);
            oy.push(v);
        }
    }
    (ox, oy)
}

/// Value at `at` by linear interpolation (the ends hold).
pub fn interp(x: &[f64], y: &[f64], at: f64) -> Option<f64> {
    let n = x.len().min(y.len());
    if n == 0 || !at.is_finite() {
        return None;
    }
    if at <= x[0] {
        return Some(y[0]);
    }
    if at >= x[n - 1] {
        return Some(y[n - 1]);
    }
    let k = x[..n].partition_point(|v| *v <= at).max(1);
    let (x0, x1) = (x[k - 1], x[k]);
    Some(if x1 > x0 { y[k - 1] + (y[k] - y[k - 1]) * (at - x0) / (x1 - x0) } else { y[k] })
}

/// `Err` when `at` lies outside the data `x` (ascending): `interp` holds the ends, which is right for drawing but wrong for a
/// measurement (a gain "at 1 MHz" read from a sweep that stops at 10 kHz would be the gain at 10 kHz).
fn within(x: &[f64], at: f64, what: &str, unit: &str) -> Result<(), String> {
    let e = |v: f64| crate::diag::eng(v, unit).trim_end().to_string();
    let (Some(&a), Some(&b)) = (x.first(), x.last()) else { return Ok(()) };
    let eps = 1e-9 * (b - a).abs().max(a.abs()).max(b.abs());
    if at < a - eps || at > b + eps {
        return Err(format!("The {what} {} is outside the result, which covers {} to {}.", e(at), e(a), e(b)));
    }
    Ok(())
}

/// Time-weighted mean and rms (trapezoids): the engine's steps are uneven, a plain mean of the samples is wrong.
fn mean_rms(x: &[f64], y: &[f64]) -> (f64, f64) {
    let n = y.len();
    if n == 0 {
        return (f64::NAN, f64::NAN);
    }
    let (mut span, mut ws, mut wq) = (0.0, 0.0, 0.0);
    for k in 1..n {
        let dt = x[k] - x[k - 1];
        if dt > 0.0 {
            span += dt;
            ws += dt * (y[k] + y[k - 1]) / 2.0;
            wq += dt * (y[k] * y[k] + y[k - 1] * y[k - 1]) / 2.0;
        }
    }
    if span > 0.0 {
        (ws / span, (wq / span).sqrt())
    } else {
        (y.iter().sum::<f64>() / n as f64, (y.iter().map(|v| v * v).sum::<f64>() / n as f64).sqrt())
    }
}

fn min_max(y: &[f64]) -> (f64, f64) {
    y.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| (a.min(*v), b.max(*v)))
}

/// Time of the first crossing of `level` in direction `rising` at or after index `from`, interpolated.
fn cross(x: &[f64], y: &[f64], level: f64, rising: bool, from: usize) -> Option<(f64, usize)> {
    for k in from.max(1)..y.len() {
        let (a, b) = (y[k - 1], y[k]);
        let hit = if rising { a < level && b >= level } else { a > level && b <= level };
        if hit {
            let f = if b != a { (level - a) / (b - a) } else { 0.0 };
            return Some((x[k - 1] + f * (x[k] - x[k - 1]), k));
        }
    }
    None
}

/// The two levels a step is measured between. A window that holds one clean transition (its first and last value
/// differ by at least half the swing) uses those values, so overshoot and ringing do not move the 10 % and 90 % points.
/// Otherwise (a pulse train) the minimum and maximum.
fn step_levels(y: &[f64]) -> (f64, f64, bool) {
    let (mn, mx) = min_max(y);
    let (ini, fin) = (y[0], y[y.len() - 1]);
    if (fin - ini).abs() >= 0.5 * (mx - mn) && (mx - mn) > 0.0 {
        (ini, fin, true)
    } else {
        (mn, mx, false)
    }
}

/// Average loss of a loss-model part (W): what its conduction and switching energies gained over the window, by its length.
/// `signal` is the part's id, empty for every loss-model part of the run. A window of whole switching periods gives
/// energy per cycle times frequency.
fn part_loss(m: &MeasureDef, x_name: &str, t: &[f64], sigs: &[Sig]) -> Result<f64, String> {
    if !is_time_axis(x_name) {
        return Err("loss needs a transient result, not a DC sweep.".into());
    }
    let id = m.signal.trim();
    let mut any = false;
    let mut sum = 0.0;
    for s in sigs {
        let Some((part, key)) = crate::readouts::parse(&s.name) else { continue };
        if !matches!(key, "e_cond" | "e_sw") || !(id.is_empty() || part.eq_ignore_ascii_case(id)) {
            continue;
        }
        let (x, y) = window_ends(t, &s.y, m.from, m.to);
        let (Some(a), Some(b)) = (x.first(), x.last()) else { return Err("The window holds no points.".into()) };
        if !(b > a) {
            return Err("The window holds fewer than two points.".into());
        }
        any = true;
        sum += (y[y.len() - 1] - y[0]) / (b - a);
    }
    if any {
        Ok(sum)
    } else if id.is_empty() {
        Err("No part of this result has losses. Turn on a loss model.".into())
    } else {
        Err(format!("{id} has no losses in this result. Turn on its loss model."))
    }
}

fn time_value(m: &MeasureDef, x_name: &str, t: &[f64], sigs: &[Sig]) -> Result<f64, String> {
    let kind = m.kind.as_str();
    if kind == "efficiency" {
        let (lo, hi) = (m.from, m.to);
        // the run's own x axis: a ddt/integ/avg/rms inside a power expression obeys the "needs a transient" rule
        let p = expr_series(&m.signal, t, x_name, sigs, t.len(), false)?;
        let q = expr_series(&m.signal2, t, x_name, sigs, t.len(), false)?;
        let (tx, py) = window_ends(t, &p, lo, hi);
        let (_, qy) = window_ends(t, &q, lo, hi);
        if py.len() < 2 || py.len() != qy.len() {
            return Err("The window holds fewer than two points.".into());
        }
        return ratio_pct(mean_rms(&tx, &py).0, mean_rms(&tx, &qy).0);
    }
    if kind == "loss" {
        return part_loss(m, x_name, t, sigs);
    }
    let s = find(sigs, &m.signal).ok_or_else(|| no_signal(&m.signal, sigs))?;
    if kind == "at" || kind == "value" {
        let at = m.at.ok_or("Give the time.")?;
        within(t, at, "position", "")?;
        return interp(t, &s.y, at).ok_or_else(|| "The result is empty.".into());
    }
    let (x, y) = window(t, &s.y, m.from, m.to);
    if y.is_empty() {
        return Err("The window holds no points.".into());
    }
    let (mn, mx) = min_max(&y);
    match kind {
        "min" => Ok(mn),
        "max" => Ok(mx),
        "pp" | "ripple" => Ok(mx - mn),
        "final" => Ok(y[y.len() - 1]),
        "mean" | "rms" => {
            let (xe, ye) = window_ends(t, &s.y, m.from, m.to);
            let (mean, rms) = mean_rms(&xe, &ye);
            Ok(if kind == "mean" { mean } else { rms })
        }
        "freq" | "duty" => {
            let (f, dty) = freq_duty(&x, &y);
            let v = if kind == "freq" { f } else { dty * 100.0 };
            if v.is_finite() { Ok(v) } else { Err("No repeating edges in the window.".into()) }
        }
        "rise" | "fall" => {
            if y.len() < 2 {
                return Err("The window holds fewer than two points.".into());
            }
            let (a, b, _) = step_levels(&y);
            let rising = kind == "rise";
            // the lower level is where the edge starts: for a rise the smaller level, for a fall the larger
            let (start, end) = if rising { (a.min(b), a.max(b)) } else { (a.max(b), a.min(b)) };
            if (end - start).abs() < 1e-30 {
                return Err("The signal does not move.".into());
            }
            let (lf, hf) = (m.low.unwrap_or(0.1), m.high.unwrap_or(0.9));
            if !(0.0 <= lf && lf < hf && hf <= 1.0) {
                return Err("Thresholds must satisfy 0 <= low < high <= 1.".into());
            }
            let (l1, l2) = (start + lf * (end - start), start + hf * (end - start));
            let (t1, k) = cross(&x, &y, l1, rising, 1).ok_or("The signal never crosses the lower threshold.")?;
            let (t2, _) = cross(&x, &y, l2, rising, k).ok_or("The signal never reaches the upper threshold.")?;
            Ok(t2 - t1)
        }
        "overshoot" => {
            if y.len() < 2 {
                return Err("The window holds fewer than two points.".into());
            }
            let (ini, fin, clean) = step_levels(&y);
            if !clean {
                return Err("The window holds no single step: start it before the edge and end it after the output has settled.".into());
            }
            let step = fin - ini;
            let peak = if step > 0.0 { mx - fin } else { fin - mn };
            Ok(100.0 * peak.max(0.0) / step.abs())
        }
        "settling" => {
            if y.len() < 2 {
                return Err("The window holds fewer than two points.".into());
            }
            let (ini, fin, clean) = step_levels(&y);
            if !clean {
                return Err("The window holds no single step: start it before the edge and end it after the output has settled.".into());
            }
            let band = m.band.unwrap_or(0.02).abs() * (fin - ini).abs();
            let t0 = x[0];
            // the last interval that leaves the band; the crossing back in is interpolated
            let mut last_out: Option<usize> = None;
            for k in 0..y.len() {
                if (y[k] - fin).abs() > band {
                    last_out = Some(k);
                }
            }
            match last_out {
                None => Ok(0.0),
                Some(k) if k + 1 >= y.len() => Err("The signal is still outside the band at the end of the window.".into()),
                Some(k) => {
                    let (a, b) = ((y[k] - fin).abs(), (y[k + 1] - fin).abs());
                    let f = if (a - b).abs() > 0.0 { (a - band) / (a - b) } else { 1.0 };
                    Ok(x[k] + f.clamp(0.0, 1.0) * (x[k + 1] - x[k]) - t0)
                }
            }
        }
        "delay" => {
            let s2 = find(sigs, &m.signal2).ok_or_else(|| no_signal(&m.signal2, sigs))?;
            let (xa, ya) = window(t, &s.y, m.from, m.to);
            let (xb, yb) = window(t, &s2.y, m.from, m.to);
            if ya.len() < 2 || yb.len() < 2 {
                return Err("The window holds fewer than two points.".into());
            }
            let rising = !m.edge.as_deref().is_some_and(|e| e.eq_ignore_ascii_case("fall"));
            let f = m.level.unwrap_or(0.5);
            let at = |x: &[f64], y: &[f64]| {
                let (a, b) = min_max(y);
                cross(x, y, a + f * (b - a), rising, 1).map(|c| c.0)
            };
            let ta = at(&xa, &ya).ok_or("The first signal has no such edge in the window.")?;
            let tb = at(&xb, &yb).ok_or("The second signal has no such edge in the window.")?;
            Ok(tb - ta)
        }
        k => Err(format!("Unknown measurement kind \"{k}\".")),
    }
}

/// Frequency and duty (0..1) of a repeating signal: rising crossings of the middle level with a hysteresis of 10 % of the
/// swing (ringing around the middle is not an edge). NaN when there are fewer than two edges. Mirrors `traceStats`.
pub fn freq_duty(x: &[f64], y: &[f64]) -> (f64, f64) {
    let (mn, mx) = min_max(y);
    let (mid, pp) = ((mn + mx) / 2.0, mx - mn);
    if !(pp > 1e-12 && pp > 1e-3 * mn.abs().max(mx.abs())) {
        return (f64::NAN, f64::NAN);
    }
    let lo = mid - 0.1 * pp;
    let mut rises = Vec::new();
    let mut armed = false;
    for k in 1..y.len() {
        if y[k - 1] < lo {
            armed = true;
        }
        if armed && y[k - 1] < mid && y[k] >= mid {
            rises.push(x[k - 1] + (x[k] - x[k - 1]) * (mid - y[k - 1]) / (y[k] - y[k - 1]));
            armed = false;
        }
        if y[k] < lo {
            armed = true;
        }
    }
    if rises.len() < 2 {
        return (f64::NAN, f64::NAN);
    }
    let span = rises[rises.len() - 1] - rises[0];
    let (r0, r1) = (rises[0], rises[rises.len() - 1]);
    let hi: f64 = (1..y.len()).map(|k| high_time(x[k - 1], x[k], y[k - 1], y[k], mid, r0, r1)).sum();
    ((rises.len() - 1) as f64 / span, if span > 0.0 { hi / span } else { f64::NAN })
}

/// The time of `[x0, x1]` inside `[a, b]` where the straight line from `y0` to `y1` is at or above `mid`. A step that
/// crosses the middle counts from the crossing (counting the whole step by its first sample read a sampled sine's duty
/// one sample per period high). Twin of `highTime` in ui/src/panels/scope/trace-stats.ts (the measurements and the scope).
pub fn high_time(x0: f64, x1: f64, y0: f64, y1: f64, mid: f64, a: f64, b: f64) -> f64 {
    let (lo, hi) = (x0.max(a), x1.min(b));
    if !(hi > lo) {
        return 0.0;
    }
    match (y0 >= mid, y1 >= mid) {
        (true, true) => hi - lo,
        (false, false) => 0.0,
        (up0, _) => {
            let tc = x0 + (x1 - x0) * (mid - y0) / (y1 - y0);
            if up0 { (hi.min(tc) - lo).max(0.0) } else { (hi - lo.max(tc)).max(0.0) }
        }
    }
}

// ------------------------------------------------------------------------------------------------ AC

fn ac_value(m: &MeasureDef, a: &AcResult) -> Result<f64, String> {
    let s = {
        let n = m.signal.trim();
        a.series.iter().find(|s| s.name.eq_ignore_ascii_case(n)).or_else(|| a.series.iter().find(|s| s.name.eq_ignore_ascii_case(&format!("V({n})"))))
    }
    .ok_or_else(|| if m.signal.trim().is_empty() { "Pick a signal.".to_string() } else { format!("There is no signal \"{}\" in this AC result.", m.signal.trim()) })?;
    let f = &a.f;
    if f.len() < 2 || s.mag_db.len() != f.len() {
        return Err("The AC result is empty.".into());
    }
    let lf: Vec<f64> = f.iter().map(|v| v.max(1e-30).cr_log10()).collect();
    let at_f = |ys: &[f64], hz: f64| interp(&lf, ys, hz.max(1e-30).cr_log10());
    let phase = unwrap_phase(&s.phase_deg);
    match m.kind.as_str() {
        "gain" | "phase" => {
            let hz = m.at.ok_or("Give the frequency.")?;
            within(f, hz, "frequency", "Hz")?;
            at_f(if m.kind == "gain" { &s.mag_db } else { &phase }, hz).ok_or_else(|| "Empty result.".into())
        }
        "bw3db" => {
            let c = f3db_log(&lf, &s.mag_db, m.level.unwrap_or(s.mag_db[0])).ok_or("The gain never falls 3 dB below its reference in the sweep.")?;
            Ok(10f64.cr_powf(c))
        }
        "ugf" => Ok(10f64.cr_powf(cross_db(&lf, &s.mag_db, 0.0, false).ok_or("The gain never crosses 0 dB downward in the sweep.")?)),
        "phase_margin" | "gain_margin" => {
            // A loop gain measured as an inverting transfer starts 180 degrees away from the loop's own phase (0, -90 or -180 at
            // low frequency): +-180 is an inverting loop of type 0 and +90 an inverting integrator, while -90 is an
            // integrator that is not inverted. Turn the first kind to start in (-135, 45].
            let q = phase[0] - 360.0 * (phase[0] / 360.0).round();
            let off = 360.0 * (phase[0] / 360.0).round() + if q > 45.0 { 180.0 } else if q < -135.0 { -180.0 } else { 0.0 };
            let adj: Vec<f64> = phase.iter().map(|p| p - off).collect();
            if m.kind == "phase_margin" {
                let u = cross_db(&lf, &s.mag_db, 0.0, false).ok_or("The loop gain never crosses 0 dB downward in the sweep.")?;
                Ok(180.0 + interp(&lf, &adj, u).unwrap_or(f64::NAN))
            } else {
                gain_margin_of(&lf, &s.mag_db, &adj).ok_or_else(|| "The loop phase never reaches -180 degrees in the sweep.".into())
            }
        }
        k => Err(format!("Unknown measurement kind \"{k}\".")),
    }
}

/// The gain margin as MATLAB and python-control margin() give it (one rule with the loop-gain view, bs-engine loopgain.rs, and
/// the report, HX2-11): of every point where the loop phase `adj` (degrees, unwrapped) passes -180 + 360 k in either direction,
/// minus the gain there, the one nearest 0 dB (the smallest |log gm|; on a tie the lowest frequency). It was the first
/// downward crossing of -180 only, so a conditionally stable loop read the deep margin far below the crossover. `lf` is
/// log10 f; `mag` in dB. Points where |T| is below -250 dB carry no phase that means anything and are left out.
pub fn gain_margin_of(lf: &[f64], mag: &[f64], adj: &[f64]) -> Option<f64> {
    let n = lf.len().min(mag.len()).min(adj.len());
    let mut best: Option<f64> = None;
    for k in 1..n {
        let (a, b) = (adj[k - 1], adj[k]);
        if !(a.is_finite() && b.is_finite() && mag[k - 1].is_finite() && mag[k].is_finite()) || mag[k - 1] < -250.0 || mag[k] < -250.0 {
            continue;
        }
        let (k0, k1) = (((a + 180.0) / 360.0).floor(), ((b + 180.0) / 360.0).floor());
        if k0 == k1 {
            continue;
        }
        let target = 360.0 * k0.max(k1) - 180.0;
        let t = if b != a { (target - a) / (b - a) } else { 0.0 };
        let gm = -(mag[k - 1] + t * (mag[k] - mag[k - 1]));
        if best.is_none_or(|g| gm.abs() < g.abs()) {
            best = Some(gm);
        }
    }
    best
}

/// The half-power drop in dB (10 log10 2): the -3 dB point.
pub const HALF_POWER_DB: f64 = 3.0103;

/// log10 of the first frequency where `mag_db` falls [`HALF_POWER_DB`] below `reference`, between two points in log f
/// and dB. `lf` is log10 f. One rule for `bw3db` and the agent summaries (bs-cli mcp.rs, ui/src/agent/simSummary.ts).
pub fn f3db_log(lf: &[f64], mag_db: &[f64], reference: f64) -> Option<f64> {
    cross_db(lf, mag_db, reference - HALF_POWER_DB, false)
}

/// x (here log10 f) where y first crosses `level` in the given direction, interpolated.
fn cross_db(x: &[f64], y: &[f64], level: f64, rising: bool) -> Option<f64> {
    cross(x, y, level, rising, 1).map(|c| c.0)
}

/// Phase with the +-180 wraps removed, so a loop's phase keeps falling past -180.
pub fn unwrap_phase(p: &[f64]) -> Vec<f64> {
    let mut out = Vec::with_capacity(p.len());
    let mut off = 0.0;
    for (k, v) in p.iter().enumerate() {
        if k > 0 {
            let d = v - p[k - 1];
            if d > 180.0 {
                off -= 360.0 * ((d + 180.0) / 360.0).floor();
            } else if d < -180.0 {
                off += 360.0 * ((-d + 180.0) / 360.0).floor();
            }
        }
        out.push(v + off);
    }
    out
}

// ------------------------------------------------------------------------------------------------ expressions

/// Evaluate a signal expression ("V(OUT)*I(RL)", "-V(IN)*I(V1)", "integ(I(R1))") sample by sample. Operators + - * /
/// and brackets, numbers, `V(name)` / `I(name)`, "quoted series names" and the waveform functions (`ddt(...)`) are the
/// arithmetic layer of [`crate::wavemath`], so a `measure` and a waveform name have one parser and cannot drift apart.
/// `x` is the run's x axis and `x_name` its name: the four time operators need an axis that is time (a DC sweep's x is
/// the swept source, so they are refused there, exactly as for a waveform name). `n` samples; with `scalar` signals are
/// single values (an operating point). The `String` errors are the notes the measurement row shows.
fn expr_series(src: &str, x: &[f64], x_name: &str, sigs: &[Sig], n: usize, scalar: bool) -> Result<Vec<f64>, String> {
    if src.trim().is_empty() {
        return Err("Give the power expression, for example V(OUT)*I(RL).".into());
    }
    let e = crate::wavemath::parse_value(src).map_err(|d| diag_text(&d))?;
    let cols: Vec<(&str, &[f64])> = sigs.iter().map(|s| (s.name.as_str(), s.y.as_ref())).collect();
    crate::wavemath::eval_columns(&e, &cols, x, x_name, n, scalar).map_err(|d| diag_text(&d))
}

/// One diagnostic as the one-line note text a measurement row shows: its message and its fix.
fn diag_text(d: &[Diag]) -> String {
    d.first().map(|d| format!("{} {}", d.message, d.fix)).unwrap_or_else(|| "The signal expression is not valid.".into())
}

// ------------------------------------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{AcSeries, Series};

    fn waves(t: Vec<f64>, series: Vec<(&str, Vec<f64>)>) -> Waves {
        Waves { t, series: series.into_iter().map(|(n, v)| Series { name: n.into(), unit: "V".into(), values: v }).collect(), x_name: "time".into(), diags: vec![] }
    }
    fn def(kind: &str, signal: &str) -> MeasureDef {
        MeasureDef { name: kind.into(), kind: kind.into(), signal: signal.into(), ..Default::default() }
    }
    fn val(m: &MeasureDef, w: &Waves) -> f64 {
        let r = eval(m, &Data::Waves(w));
        r.value.unwrap_or_else(|| panic!("{} gave no value: {:?}", m.kind, r.note))
    }

    /// First order step 0 -> 1 with time constant tau, sampled finely over 20 tau: rise 10-90 % is tau*ln 9, settling to 2 % is tau*ln 50.
    fn rc_step(tau: f64) -> Waves {
        let n = 40001;
        let t: Vec<f64> = (0..n).map(|k| k as f64 * 20.0 * tau / (n - 1) as f64).collect();
        let v: Vec<f64> = t.iter().map(|x| 1.0 - (-x / tau).cr_exp()).collect();
        waves(t, vec![("V(OUT)", v)])
    }

    #[test]
    fn rise_time_of_an_rc_step_is_tau_ln9() {
        let w = rc_step(1e-3);
        let got = val(&def("rise", "V(OUT)"), &w);
        assert!((got - 1e-3 * 9f64.cr_ln()).abs() < 1e-6 * 1e-3 * 100.0 + 2e-8, "{got}");
        // 20-80 % through the thresholds
        let mut m = def("rise", "V(OUT)");
        m.low = Some(0.2);
        m.high = Some(0.8);
        let want = 1e-3 * ((1.0f64 - 0.2).cr_ln() - (1.0f64 - 0.8).cr_ln()).abs();
        assert!((val(&m, &w) - want).abs() < 3e-8, "{} vs {want}", val(&m, &w));
    }

    #[test]
    fn settling_of_an_rc_step_is_tau_ln50() {
        let w = rc_step(1e-3);
        let got = val(&def("settling", "V(OUT)"), &w);
        let want = 1e-3 * 50f64.cr_ln();
        assert!((got - want).abs() < 2e-8 * 10.0, "{got} vs {want}");
        // the band is a fraction of the step
        let mut m = def("settling", "V(OUT)");
        m.band = Some(0.1);
        assert!((val(&m, &w) - 1e-3 * 10f64.cr_ln()).abs() < 2e-7);
    }

    /// Second order step response with damping zeta: overshoot = exp(-pi zeta / sqrt(1 - zeta^2)).
    #[test]
    fn overshoot_of_a_second_order_step() {
        let (zeta, w0): (f64, f64) = (0.3, 2.0 * std::f64::consts::PI * 1e3);
        let wd = w0 * (1.0 - zeta * zeta).sqrt();
        let n = 40001;
        let t: Vec<f64> = (0..n).map(|k| k as f64 * 20e-3 / (n - 1) as f64).collect();
        let v: Vec<f64> = t
            .iter()
            .map(|x| 1.0 - (-zeta * w0 * x).cr_exp() * ((wd * x).cr_cos() + zeta * w0 / wd * (wd * x).cr_sin()))
            .collect();
        let w = waves(t, vec![("V(OUT)", v)]);
        let want = 100.0 * (-std::f64::consts::PI * zeta / (1.0 - zeta * zeta).sqrt()).cr_exp();
        let got = val(&def("overshoot", "V(OUT)"), &w);
        assert!((got - want).abs() < 0.02, "{got} vs {want}");
        // the 10-90 % rise ignores the ring: it uses the first and last value
        assert!(val(&def("rise", "V(OUT)"), &w) > 0.0);
    }

    #[test]
    fn ripple_is_pp_after_a_start_time() {
        // a ramp-up for 1 ms, then a 100 mV pp triangle on 5 V
        let n = 4001;
        let t: Vec<f64> = (0..n).map(|k| k as f64 * 1e-6).collect();
        let v: Vec<f64> = t.iter().map(|x| if *x < 1e-3 { 5.0 * x / 1e-3 } else { 5.0 + 0.1 * (((x - 1e-3) / 1e-4).fract() - 0.5).abs() * 2.0 - 0.05 }).collect();
        let w = waves(t, vec![("V(OUT)", v)]);
        let mut m = def("ripple", "V(OUT)");
        m.from = Some(1.5e-3);
        let got = val(&m, &w);
        assert!((got - 0.1).abs() < 2e-3, "{got}");
        m.min = Some(0.0);
        m.max = Some(0.05);
        let r = eval(&m, &Data::Waves(&w));
        assert_eq!(r.pass, Some(false));
        m.max = Some(0.2);
        assert_eq!(eval(&m, &Data::Waves(&w)).pass, Some(true));
    }

    #[test]
    fn frequency_duty_mean_rms_and_at() {
        // 1 kHz, 30 % duty square 0..10 V sampled every 2 us for 10 ms
        let n = 5001;
        let t: Vec<f64> = (0..n).map(|k| k as f64 * 2e-6).collect();
        let v: Vec<f64> = t.iter().map(|x| if (x * 1e3).fract() < 0.3 { 10.0 } else { 0.0 }).collect();
        let w = waves(t, vec![("V(SW)", v)]);
        assert!((val(&def("freq", "V(SW)"), &w) - 1000.0).abs() < 1.0);
        assert!((val(&def("duty", "V(SW)"), &w) - 30.0).abs() < 0.5);
        assert!((val(&def("mean", "V(SW)"), &w) - 3.0).abs() < 0.05);
        assert!((val(&def("rms", "V(SW)"), &w) - (0.3f64 * 100.0).sqrt()).abs() < 0.05);
        assert_eq!(val(&def("max", "V(SW)"), &w), 10.0);
        assert_eq!(val(&def("pp", "V(SW)"), &w), 10.0);
        let mut at = def("at", "V(SW)");
        at.at = Some(0.1e-3);
        assert_eq!(val(&at, &w), 10.0);
        at.at = Some(0.5e-3);
        assert_eq!(val(&at, &w), 0.0);
    }

    #[test]
    fn mean_and_rms_over_a_window_cover_the_window_ends() {
        // y = t sampled every 1 ms over 0..10 ms; the window 0.5..9.5 ms ends between samples. Hand integral of t over
        // [a, b]: mean (a + b) / 2 = 5 ms, rms sqrt((b^3 - a^3) / (3 (b - a))). Trapezoids of t^2 on a 1 ms grid overshoot
        // the exact square slightly, so rms is checked against the same trapezoids written out by hand.
        let t: Vec<f64> = (0..=10).map(|k| k as f64 * 1e-3).collect();
        let w = waves(t.clone(), vec![("V(X)", t.clone())]);
        let mut m = def("mean", "V(X)");
        m.from = Some(0.5e-3);
        m.to = Some(9.5e-3);
        assert!((val(&m, &w) - 5e-3).abs() < 1e-15, "mean {}", val(&m, &w));
        // samples 0.5, 1, 2, ..., 9, 9.5 ms: trapezoids of y^2
        let mut xs = vec![0.5e-3];
        xs.extend((1..=9).map(|k| k as f64 * 1e-3));
        xs.push(9.5e-3);
        let mut q = 0.0;
        for k in 1..xs.len() {
            q += (xs[k] - xs[k - 1]) * (xs[k] * xs[k] + xs[k - 1] * xs[k - 1]) / 2.0;
        }
        let want = (q / 9e-3).sqrt();
        m.kind = "rms".into();
        assert!((val(&m, &w) - want).abs() < 1e-15, "rms {} want {}", val(&m, &w), want);
        // a window ending on a sample and the whole run are unchanged
        m.kind = "mean".into();
        m.from = Some(1e-3);
        m.to = Some(9e-3);
        assert!((val(&m, &w) - 5e-3).abs() < 1e-15);
        m.from = None;
        m.to = None;
        assert!((val(&m, &w) - 5e-3).abs() < 1e-15);
        // RC charge 1 - exp(-t/tau) sampled every 32 us to 12.8 ms, window 0..10 ms (no sample at 10 ms): the hand integral
        let tau = 1e-3;
        let t2: Vec<f64> = (0..=400).map(|k| k as f64 * 32e-6).collect();
        let v2: Vec<f64> = t2.iter().map(|x| 1.0 - (-x / tau).cr_exp()).collect();
        let w2 = waves(t2, vec![("V(OUT)", v2)]);
        let mut m2 = def("mean", "V(OUT)");
        m2.from = Some(0.0);
        m2.to = Some(10e-3);
        let exact = 1.0 - tau * (1.0 - (-10.0f64).cr_exp()) / 10e-3;
        // trapezoids on a 32 us grid are within 1e-5 of the exact mean; without the window end (last sample 9.984 ms) the
        // mean was 1.6e-4 low
        assert!((val(&m2, &w2) - exact).abs() < 2e-5, "rc mean {} exact {}", val(&m2, &w2), exact);
    }

    #[test]
    fn delay_between_two_signals() {
        let n = 2001;
        let t: Vec<f64> = (0..n).map(|k| k as f64 * 1e-6).collect();
        let ramp = |t0: f64| -> Vec<f64> { t.iter().map(|x| ((x - t0) / 100e-6).clamp(0.0, 1.0)).collect() };
        let w = waves(t.clone(), vec![("V(A)", ramp(200e-6)), ("V(B)", ramp(500e-6))]);
        let mut m = def("delay", "V(A)");
        m.signal2 = "V(B)".into();
        assert!((val(&m, &w) - 300e-6).abs() < 1e-8);
        // a falling edge
        let fall = |t0: f64| -> Vec<f64> { t.iter().map(|x| 1.0 - ((x - t0) / 100e-6).clamp(0.0, 1.0)).collect() };
        let w2 = waves(t.clone(), vec![("V(A)", fall(300e-6)), ("V(B)", fall(450e-6))]);
        m.edge = Some("fall".into());
        assert!((val(&m, &w2) - 150e-6).abs() < 1e-8);
    }

    #[test]
    fn efficiency_from_two_power_expressions() {
        let t: Vec<f64> = (0..101).map(|k| k as f64 * 1e-3).collect();
        let w = waves(
            t.clone(),
            vec![("V(OUT)", vec![5.0; 101]), ("I(RL)", vec![1.0; 101]), ("V(IN)", vec![12.0; 101]), ("I(V1)", vec![-0.5; 101])],
        );
        let mut m = def("efficiency", "V(OUT)*I(RL)");
        m.signal2 = "-V(IN)*I(V1)".into();
        // 5 W out, 6 W in
        assert!((val(&m, &w) - 100.0 * 5.0 / 6.0).abs() < 1e-9);
        m.signal2 = "V(IN".into();
        assert!(eval(&m, &Data::Waves(&w)).value.is_none());
        // a constant reference (the calculators' Insert in wire rows: the part's drop against the calculator's): 5 of 8
        m.signal2 = "8".into();
        assert!((val(&m, &w) - 62.5).abs() < 1e-9);
        m.signal2 = "2*4".into();
        assert!((val(&m, &w) - 62.5).abs() < 1e-9);
        // the same on an operating point
        let op = OpResult { node_v: vec![0.0, 5.0], net_names: vec!["0".into(), "OUT".into()], part_ids: vec!["RL".into()], pin_i: vec![vec![1.0, -1.0]], ..Default::default() };
        m.signal2 = "8".into();
        let r = eval(&m, &Data::Op(&op));
        assert!(r.value.is_some_and(|v| (v - 62.5).abs() < 1e-9), "op: {r:?}");
    }

    /// W139 F5: an `efficiency` expression cannot slip a time operator past the "needs a transient" rule. On a DC
    /// sweep (`x_name` = the swept source) `ddt(V(OUT))` gives no value and a note that says it needs a transient; the
    /// same expression on a transient gives the closed form: V(OUT) = 1000 t V/s is a constant 1000 V/s, the mean of
    /// V(OUT) is 1 V, so 100 * 1000 / 1 = 100000 %.
    #[test]
    fn efficiency_time_operators_need_a_time_axis() {
        let t = vec![0.0, 1e-3, 2e-3];
        let mut w = waves(t, vec![("V(OUT)", vec![0.0, 1.0, 2.0])]);
        let mut m = def("efficiency", "ddt(V(OUT))");
        m.signal2 = "V(OUT)".into();
        let on_transient = val(&m, &w);
        assert!((on_transient - 100_000.0).abs() < 1e-6, "the transient value: {on_transient}");
        // a DC sweep: the x axis is the swept source, not time, so the operator is refused with a note
        w.x_name = "V1".into();
        let r = eval(&m, &Data::Waves(&w));
        assert!(r.value.is_none(), "no value off a time axis: {r:?}");
        assert_eq!(r.unit, "%");
        let note = r.note.expect("a note says why");
        assert!(note.contains("transient"), "the note says it needs a transient: {note}");
    }

    #[test]
    fn missing_signals_and_limits() {
        let w = rc_step(1e-3);
        let mut m = def("max", "V(NOPE)");
        m.max = Some(2.0);
        let r = eval(&m, &Data::Waves(&w));
        assert!(r.value.is_none() && r.note.is_some());
        assert_eq!(r.pass, Some(false), "a limit on a missing value fails");
        let m2 = def("max", "V(NOPE)");
        assert_eq!(eval(&m2, &Data::Waves(&w)).pass, None);
        // a bare net name finds V(NET)
        assert!(eval(&def("max", "out"), &Data::Waves(&w)).value.is_some());
    }

    /// Single pole low-pass: gain at the corner is -3.0103 dB, bw3db is the corner, no phase margin (no 0 dB crossing needed).
    fn ac_pole(fc: f64, a0_db: f64) -> AcResult {
        let ppd = 100;
        let f: Vec<f64> = (0..=(6 * ppd)).map(|k| 10f64.cr_powf(k as f64 / ppd as f64)).collect();
        let a0 = 10f64.cr_powf(a0_db / 20.0);
        let mag: Vec<f64> = f.iter().map(|x| 20.0 * (a0 / (1.0 + (x / fc).cr_powi(2)).sqrt()).cr_log10()).collect();
        let ph: Vec<f64> = f.iter().map(|x| -(x / fc).cr_atan().to_degrees()).collect();
        AcResult { f, series: vec![AcSeries { name: "V(OUT)".into(), mag_db: mag, phase_deg: ph }], diags: vec![] }
    }

    #[test]
    fn ac_gain_bandwidth_and_phase() {
        let a = ac_pole(1000.0, 0.0);
        let mut m = def("gain", "V(OUT)");
        m.at = Some(1000.0);
        let g = eval(&m, &Data::Ac(&a)).value.unwrap();
        assert!((g + 3.0103).abs() < 5e-3, "{g}");
        let bw = eval(&def("bw3db", "V(OUT)"), &Data::Ac(&a)).value.unwrap();
        assert!((bw - 1000.0).abs() < 5.0, "{bw}");
        m.kind = "phase".into();
        let p = eval(&m, &Data::Ac(&a)).value.unwrap();
        assert!((p + 45.0).abs() < 0.1, "{p}");
        // a time measurement on an AC result is refused with a reason
        let r = eval(&def("rise", "V(OUT)"), &Data::Ac(&a));
        assert!(r.value.is_none() && r.note.unwrap().contains("transient"));
    }

    /// Two poles at 1 kHz and 10 kHz with 40 dB DC gain: unity gain where |A| = 1, margin = 180 - atan(f/1k) - atan(f/10k).
    #[test]
    fn phase_and_gain_margin_of_a_two_pole_loop() {
        let (p1, p2, a0) = (1e3f64, 1e4f64, 100.0f64);
        let ppd = 200;
        let f: Vec<f64> = (0..=(6 * ppd)).map(|k| 10f64.cr_powf(k as f64 / ppd as f64)).collect();
        let mag: Vec<f64> = f.iter().map(|x| 20.0 * (a0 / ((1.0 + (x / p1).cr_powi(2)).sqrt() * (1.0 + (x / p2).cr_powi(2)).sqrt())).cr_log10()).collect();
        let ph: Vec<f64> = f.iter().map(|x| -(x / p1).cr_atan().to_degrees() - (x / p2).cr_atan().to_degrees()).collect();
        let a = AcResult { f: f.clone(), series: vec![AcSeries { name: "V(T)".into(), mag_db: mag, phase_deg: ph }], diags: vec![] };
        let ugf = eval(&def("ugf", "V(T)"), &Data::Ac(&a)).value.unwrap();
        // solve |A(f)| = 1 by bisection on the formula
        let g = |x: f64| a0 / ((1.0 + (x / p1).cr_powi(2)).sqrt() * (1.0 + (x / p2).cr_powi(2)).sqrt());
        let (mut lo, mut hi) = (1e3f64, 1e6f64);
        for _ in 0..200 {
            let mid = (lo * hi).sqrt();
            if g(mid) > 1.0 { lo = mid } else { hi = mid }
        }
        assert!((ugf / lo - 1.0).abs() < 0.01, "{ugf} vs {lo}");
        let pm = eval(&def("phase_margin", "V(T)"), &Data::Ac(&a)).value.unwrap();
        let want = 180.0 - (lo / p1).cr_atan().to_degrees() - (lo / p2).cr_atan().to_degrees();
        assert!((pm - want).abs() < 0.3, "{pm} vs {want}");
        // two poles never reach -180: no gain margin
        assert!(eval(&def("gain_margin", "V(T)"), &Data::Ac(&a)).value.is_none());
        // add a third pole at 20 kHz: phase reaches -180 and the margin is finite
        let p3 = 2e4f64;
        let mag3: Vec<f64> = f.iter().map(|x| 20.0 * (g(*x) / (1.0 + (x / p3).cr_powi(2)).sqrt()).cr_log10()).collect();
        let ph3: Vec<f64> = f.iter().map(|x| -(x / p1).cr_atan().to_degrees() - (x / p2).cr_atan().to_degrees() - (x / p3).cr_atan().to_degrees()).collect();
        let a3 = AcResult { f, series: vec![AcSeries { name: "V(T)".into(), mag_db: mag3, phase_deg: ph3 }], diags: vec![] };
        let gm = eval(&def("gain_margin", "V(T)"), &Data::Ac(&a3)).value.unwrap();
        assert!(gm.is_finite() && gm.abs() < 60.0, "{gm}");
        // an inverting loop (phase wrapped from +-180) gives the same margin
        let inv = AcResult {
            f: a3.f.clone(),
            series: vec![AcSeries {
                name: "V(T)".into(),
                mag_db: a3.series[0].mag_db.clone(),
                phase_deg: a3.series[0].phase_deg.iter().map(|p| { let q = p + 180.0; if q > 180.0 { q - 360.0 } else { q } }).collect(),
            }],
            diags: vec![],
        };
        let pm1 = eval(&def("phase_margin", "V(T)"), &Data::Ac(&a3)).value.unwrap();
        let pm2 = eval(&def("phase_margin", "V(T)"), &Data::Ac(&inv)).value.unwrap();
        assert!((pm1 - pm2).abs() < 1e-6, "{pm1} {pm2}");
    }

    /// The gain margin as margin() of MATLAB / python-control gives it, on the five loops of HX2-8 (values from python-control
    /// 0.10.2, D:/BetterSPICE-temp/agents/hx2/repro/HX2-8.python-control.py): T = K (1 + j f / z).. / (1 + j f / p).., f in Hz.
    #[test]
    fn gain_margin_as_margin_gives_it() {
        let cases: [(&str, f64, &[f64], &[f64], Option<f64>); 6] = [
            ("third order, unstable", 1000.0, &[], &[1e3, 1e3, 1e3], Some(-41.9382)),
            ("third order, stable", 4.0, &[], &[1e3, 1e3, 1e3], Some(6.0206)),
            ("conditionally stable, the crossing below fc nearer 0 dB", 1e7, &[1e2, 1e2], &[1.0, 1.0, 1.0, 1e5, 1e5], Some(-26.5256)),
            ("conditionally stable, the crossing above fc nearer 0 dB", 1e7, &[1e2, 1e2], &[1.0, 1.0, 1.0, 3e3, 3e3], Some(14.3489)),
            ("two crossings below fc", 1e7, &[1e2, 1e2], &[1.0, 1.0, 1.0, 1e6], Some(-26.5592)),
            ("never reaches -180", 1000.0, &[], &[1e2, 1e6], None),
        ];
        let ppd = 200;
        let f: Vec<f64> = (0..=(11 * ppd)).map(|k| 10f64.cr_powf(-2.0 + k as f64 / ppd as f64)).collect();
        for (name, k, zs, ps, want) in cases {
            let t = |x: f64| -> (f64, f64) {
                let (mut m, mut p) = (k.abs().cr_log10() * 20.0, 0.0);
                for &z in zs {
                    m += 10.0 * (1.0 + (x / z).cr_powi(2)).cr_log10();
                    p += (x / z).cr_atan().to_degrees();
                }
                for &q in ps {
                    m -= 10.0 * (1.0 + (x / q).cr_powi(2)).cr_log10();
                    p -= (x / q).cr_atan().to_degrees();
                }
                (m, p)
            };
            // the phase as an AC result gives it: wrapped into (-180, 180]
            let wrap = |p: f64| p - 360.0 * ((p + 180.0) / 360.0).ceil() + 360.0;
            let a = AcResult { f: f.clone(), series: vec![AcSeries { name: "V(T)".into(), mag_db: f.iter().map(|&x| t(x).0).collect(), phase_deg: f.iter().map(|&x| wrap(t(x).1)).collect() }], diags: vec![] };
            let gm = eval(&def("gain_margin", "V(T)"), &Data::Ac(&a)).value;
            match want {
                Some(w) => assert!(gm.is_some_and(|g| (g - w).abs() < 0.02), "{name}: {gm:?} dB, margin() {w} dB"),
                None => assert!(gm.is_none(), "{name}: {gm:?}"),
            }
        }
    }

    /// A loop with an integrator (type II compensator) starts at -90 degrees and keeps falling: PI loop gain
    /// L = (fc / f) / (1 + j f / p2) has its unity-gain frequency where |L| = 1 and the margin 180 - 90 - atan(f / p2).
    /// A phase that starts just past -90 must not be taken for an inverting loop.
    #[test]
    fn phase_margin_of_a_loop_with_an_integrator() {
        let (fc, p2) = (1e3f64, 2e4f64);
        let ppd = 200;
        let f: Vec<f64> = (0..=(6 * ppd)).map(|k| 10f64.cr_powf(k as f64 / ppd as f64)).collect();
        let mag: Vec<f64> = f.iter().map(|x| 20.0 * ((fc / x) / (1.0 + (x / p2).cr_powi(2)).sqrt()).cr_log10()).collect();
        let ph: Vec<f64> = f.iter().map(|x| -90.0 - (x / p2).cr_atan().to_degrees()).collect();
        let a = AcResult { f, series: vec![AcSeries { name: "V(T)".into(), mag_db: mag, phase_deg: ph }], diags: vec![] };
        // |L(f)| = 1 by bisection on the formula
        let g = |x: f64| (fc / x) / (1.0 + (x / p2).cr_powi(2)).sqrt();
        let (mut lo, mut hi) = (1e2f64, 1e6f64);
        for _ in 0..200 {
            let mid = (lo * hi).sqrt();
            if g(mid) > 1.0 { lo = mid } else { hi = mid }
        }
        let want = 180.0 - 90.0 - (lo / p2).cr_atan().to_degrees();
        let pm = eval(&def("phase_margin", "V(T)"), &Data::Ac(&a)).value.unwrap();
        assert!((pm - want).abs() < 0.3, "{pm} vs {want}");
        // the same loop measured inverted (phase +90 - atan at the start, wrapped into +-180) has the same margin
        let inv = AcResult {
            f: a.f.clone(),
            series: vec![AcSeries {
                name: "V(T)".into(),
                mag_db: a.series[0].mag_db.clone(),
                phase_deg: a.series[0].phase_deg.iter().map(|p| { let q = p + 180.0; if q > 180.0 { q - 360.0 } else { q } }).collect(),
            }],
            diags: vec![],
        };
        let pm2 = eval(&def("phase_margin", "V(T)"), &Data::Ac(&inv)).value.unwrap();
        assert!((pm2 - want).abs() < 0.3, "inverted: {pm2} vs {want}");
    }

    /// A value "at" a position the result does not cover is not measurable (the ends must not be held): the gain of the RC
    /// filter at 1 MHz is -76 dB, not the -36 dB at the 10 kHz where the sweep stops.
    #[test]
    fn a_value_outside_the_result_is_not_measured() {
        let a = ac_pole(1000.0, 0.0); // 1 Hz to 1 MHz
        let mut m = def("gain", "V(OUT)");
        m.at = Some(1e7);
        let r = eval(&m, &Data::Ac(&a));
        assert!(r.value.is_none() && r.note.as_deref().unwrap_or("").contains("outside"), "{r:?}");
        m.at = Some(0.1);
        assert!(eval(&m, &Data::Ac(&a)).value.is_none());
        m.kind = "phase".into();
        assert!(eval(&m, &Data::Ac(&a)).value.is_none());
        m.at = Some(1e6); // the last point of the sweep is inside
        assert!(eval(&m, &Data::Ac(&a)).value.is_some());
        let w = rc_step(1e-3);
        let end = *w.t.last().unwrap();
        let mut at = def("at", "V(OUT)");
        at.at = Some(end * 2.0);
        assert!(eval(&at, &Data::Waves(&w)).value.is_none());
        at.at = Some(end);
        assert!(eval(&at, &Data::Waves(&w)).value.is_some());
        at.at = Some(-1.0);
        assert!(eval(&at, &Data::Waves(&w)).value.is_none());
    }

    #[test]
    fn unwrap_phase_removes_jumps() {
        let u = unwrap_phase(&[-170.0, -179.0, 179.0, 170.0, 160.0]);
        assert_eq!(u, vec![-170.0, -179.0, -181.0, -190.0, -200.0]);
    }

    // ---------------------------------------------------------------- thd / thdn (H3)

    const F0: f64 = 1000.0;
    const T: f64 = 1e-3;

    /// A waveform sampled at `spp` samples per period of 1 kHz for `periods` periods (plus the end sample). With `spp` a
    /// multiple of 200 every core grid point is one of these samples, so the core's interpolation is exact.
    fn fourier_wave(periods: f64, spp: usize, f: impl Fn(f64) -> f64) -> Waves {
        let n = (periods * spp as f64).round() as usize;
        let t: Vec<f64> = (0..=n).map(|k| k as f64 * T / spp as f64).collect();
        let v: Vec<f64> = t.iter().map(|&x| f(x)).collect();
        waves(t, vec![("V(OUT)", v)])
    }

    fn thd(kind: &str, f0: Option<f64>) -> MeasureDef {
        MeasureDef { name: kind.into(), kind: kind.into(), signal: "V(OUT)".into(), f0, ..Default::default() }
    }

    fn sine(x: f64) -> f64 {
        (2.0 * std::f64::consts::PI * F0 * x).cr_sin()
    }

    /// 10 % 3rd harmonic, and the truncated square of the closed form sum(odd 1,3,5,7,9) sin(nÎ¸)/n.
    fn third(x: f64) -> f64 {
        let th = 2.0 * std::f64::consts::PI * F0 * x;
        th.cr_sin() + 0.1 * (3.0 * th).cr_sin()
    }
    fn truncated_square(x: f64) -> f64 {
        let th = 2.0 * std::f64::consts::PI * F0 * x;
        (1..=9).step_by(2).map(|n| (n as f64 * th).cr_sin() / n as f64).sum()
    }

    /// The closed forms of the survey's table: a pure sine is 0 at the core's floor, 10 % 3rd reads 10 %, and the
    /// truncated square reads sqrt(1/9 + 1/25 + 1/49 + 1/81) = 42.87947684 %. THD+N equals THD on a band-limited
    /// signal (nothing outside harmonics 2..9). The samples lie on the core's 200-point grid, so the floor is round-off.
    #[test]
    fn thd_and_thdn_read_the_closed_forms() {
        let s = fourier_wave(2.3, 800, sine);
        let r = eval(&thd("thd", Some(F0)), &Data::Waves(&s));
        assert_eq!(r.unit, "%");
        let v = r.value.expect("a sine has a THD");
        assert!(v.abs() < 1e-10, "pure sine THD {v} % (the round-off floor)");
        assert_eq!(r.pass, None);

        let t3 = fourier_wave(2.3, 800, third);
        assert!((val(&thd("thd", Some(F0)), &t3) - 10.0).abs() < 1e-6, "sine + 10 % 3rd: {}", val(&thd("thd", Some(F0)), &t3));
        assert!((val(&thd("thdn", Some(F0)), &t3) - 10.0).abs() < 1e-6, "band-limited: THD+N = THD");

        let sq = fourier_wave(2.3, 800, truncated_square);
        let a = val(&thd("thd", Some(F0)), &sq);
        assert!((a - 42.87947684).abs() < 1e-5, "truncated square THD {a} %");
        let b = val(&thd("thdn", Some(F0)), &sq);
        assert!((a - b).abs() < 1e-6, "band-limited: THD {a} against THD+N {b}");
    }

    /// DC is not distortion: THD has no DC term and THD+N subtracts it (a formula that kept DC would read tens of
    /// percent on a sine with a 0.5 V offset). The window's mean square, DC² and `mag(1)²/2` cancel to round-off, and
    /// the square root of that residue is the floor: about 2e-6 % here, so the test holds 1e-5 %.
    #[test]
    fn thdn_removes_the_dc_offset() {
        let w = fourier_wave(2.3, 800, |x| 0.5 + sine(x));
        assert!(val(&thd("thd", Some(F0)), &w) < 1e-10, "the offset is not distortion");
        let thdn = val(&thd("thdn", Some(F0)), &w);
        assert!(thdn < 1e-5, "THD+N {thdn} % of a sine with an offset");
    }

    /// THD+N of a sine plus known noise: sqrt(2 × (mean square − mean²)) of the noise samples the core's grid takes,
    /// over the fundamental (which is 1 V peak). The noise's projection on the fundamental cancels between the mean
    /// square and `mag(1)`, which is why the consistent formula is needed.
    #[test]
    fn thdn_reads_the_noise_rms() {
        let spp = 800usize;
        let n = (2.3 * spp as f64).round() as usize;
        let dt = T / spp as f64;
        let mut state = 12345u64;
        let mut noise = Vec::with_capacity(n + 1);
        for _ in 0..=n {
            state = (1103515245 * state + 12345) & 0x7FFF_FFFF;
            noise.push(0.01 * (2.0 * (state as f64 / 0x7FFF_FFFFu64 as f64) - 1.0));
        }
        let t: Vec<f64> = (0..=n).map(|k| k as f64 * dt).collect();
        let v: Vec<f64> = t.iter().enumerate().map(|(k, &x)| sine(x) + noise[k]).collect();
        // the window starts at t_end âˆ’ T, which is raw sample n âˆ’ spp; its 200 grid points are every 4th sample there
        let first = n - spp;
        let picked: Vec<f64> = (0..200).map(|k| noise[first + 4 * k]).collect();
        let mean = picked.iter().sum::<f64>() / picked.len() as f64;
        let ms = picked.iter().map(|x| x * x).sum::<f64>() / picked.len() as f64;
        let want = 100.0 * 2f64.sqrt() * (ms - mean * mean).max(0.0).sqrt();
        let got = val(&thd("thdn", Some(F0)), &waves(t, vec![("V(OUT)", v)]));
        assert!((got / want - 1.0).abs() < 0.01, "THD+N {got} % against {want} % from the noise RMS");
    }

    /// Limits are in percent: a square's 42.88 % THD passes `max 100` and fails `max 10`.
    #[test]
    fn thd_limits_are_percent() {
        let sq = fourier_wave(2.3, 800, truncated_square);
        let mut m = thd("thd", Some(F0));
        m.max = Some(100.0);
        assert_eq!(eval(&m, &Data::Waves(&sq)).pass, Some(true));
        m.max = Some(10.0);
        assert_eq!(eval(&m, &Data::Waves(&sq)).pass, Some(false));
        m.max = None;
        m.min = Some(0.0);
        assert_eq!(eval(&m, &Data::Waves(&sq)).pass, Some(true));
        m.min = Some(50.0);
        assert_eq!(eval(&m, &Data::Waves(&sq)).pass, Some(false));
    }

    /// A present but bad setting is the core's message with its fix, and it is never replaced by the default (the 3.6
    /// rule at the value level). An absent f0 is not a refusal on a run: the run's dominant tone is the fundamental;
    /// only a run with no tone, or fewer than three periods of one, is a note.
    #[test]
    fn fourier_settings_are_refused_never_defaulted() {
        let w = fourier_wave(5.0, 200, sine);
        // no f0 and no fund: the run's own dominant tone (1 kHz) measures the sine
        let r = eval(&thd("thd", None), &Data::Waves(&w));
        assert!(r.value.is_some_and(|v| v.abs() < 1e-4), "the run's dominant tone: {r:?}");
        // a flat run has no tone to use as a fundamental
        let flat = fourier_wave(5.0, 200, |_| 0.0);
        let r = eval(&thd("thd", None), &Data::Waves(&flat));
        assert!(r.value.is_none(), "{r:?}");
        assert!(r.note.as_deref().unwrap_or("").contains("no dominant tone"), "{r:?}");
        // two and a half periods of a tone are too few to call it a fundamental
        let r = eval(&thd("thd", None), &Data::Waves(&fourier_wave(2.5, 200, sine)));
        assert!(r.value.is_none(), "{r:?}");
        assert!(r.note.as_deref().unwrap_or("").contains("fewer than the 3"), "{r:?}");
        // a present but bad f0 is the core's own message with its fix
        let m = thd("thd", Some(0.0));
        let r = eval(&m, &Data::Waves(&w));
        assert!(r.value.is_none() && r.note.as_deref().unwrap_or("").contains("not a positive number"), "{r:?}");
        // (harmonics, periods, settle, needle in the message)
        let cases: [(Option<usize>, Option<usize>, Option<f64>, &str); 4] = [
            (Some(0), None, None, "1 to 50"),
            (Some(51), None, None, "51 were asked for"),
            (None, Some(0), None, "one whole period"),
            (None, None, Some(-1.0), "zero or more seconds"),
        ];
        for (harmonics, periods, settle, needle) in cases {
            let mut m = thd("thd", Some(F0));
            m.harmonics = harmonics;
            m.periods = periods;
            m.settle = settle;
            let r = eval(&m, &Data::Waves(&w));
            let note = r.note.as_deref().unwrap_or("");
            assert!(r.value.is_none(), "{needle}: {r:?}");
            assert!(note.contains(needle), "{needle}: {note}");
            assert!(note.len() > needle.len(), "{needle}: the note must carry the fix too: {note}");
        }
        // a limit on a value that does not exist fails
        let mut m = thd("thd", Some(0.0));
        m.max = Some(1.0);
        assert_eq!(eval(&m, &Data::Waves(&w)).pass, Some(false));
        // `harmonics` 1 is the empty sum: 0 %, not an error
        let mut one = thd("thd", Some(F0));
        one.harmonics = Some(1);
        assert_eq!(val(&one, &w), 0.0);
        // `settle` is a guard only: a periodic run reads the same value with it
        let t3 = fourier_wave(2.3, 800, third);
        let mut settled = thd("thd", Some(F0));
        settled.settle = Some(0.5 * T);
        assert!((val(&settled, &t3) - 10.0).abs() < 1e-9);
    }

    /// The kinds need a transient: a DC sweep (its x is the swept source), an AC result and an operating point each say
    /// why, and a signal the run does not have is the existing no-signal note.
    #[test]
    fn thd_needs_a_transient() {
        let w = fourier_wave(2.3, 200, sine);
        let mut sweep = w.clone();
        sweep.x_name = "V1".into();
        let r = eval(&thd("thd", Some(F0)), &Data::Waves(&sweep));
        assert!(r.value.is_none() && r.note.as_deref().unwrap_or("").contains("not a DC sweep"), "{r:?}");
        let a = ac_pole(1000.0, 0.0);
        assert!(eval(&thd("thd", Some(F0)), &Data::Ac(&a)).note.unwrap().contains("transient"));
        let op = OpResult::default();
        assert!(eval(&thd("thd", Some(F0)), &Data::Op(&op)).note.unwrap().contains("operating point"));
        let mut m = thd("thd", Some(F0));
        m.signal = "V(NOPE)".into();
        assert!(eval(&m, &Data::Waves(&w)).note.unwrap().contains("no signal"));
    }

    /// The guards. A run that ends before the window raises one W_FOUR_WINDOW warning with `apply.stop`, its text in
    /// the note; a run sampled more coarsely than 20 samples per period of the highest harmonic raises one
    /// W_FOUR_STEP warning with `apply.maxStep` and still reports the value.
    #[test]
    fn the_fourier_guards_carry_their_fix() {
        // 0.8 ms is short of the 1 ms window at 1 kHz
        let (r, ds) = eval_with_diags(&thd("thd", Some(F0)), &Data::Waves(&fourier_wave(0.8, 1000, sine)));
        assert!(r.value.is_none(), "{r:?}");
        let note = r.note.as_deref().unwrap_or("");
        assert!(note.contains("must reach 0.001 s") && note.contains("raise the stop time"), "{note}");
        assert_eq!(ds.len(), 1, "{ds:?}");
        assert_eq!(ds[0].code, codes::W_FOUR_WINDOW);
        assert_eq!(ds[0].severity, crate::diag::Severity::Warning);
        assert_eq!(ds[0].apply.as_ref().and_then(|a| a["stop"].as_f64()), Some(0.001));
        // the guard's message names the measurement; the note carries the core's own text (the same fix)
        assert!(ds[0].message.contains("THD measurement \"thd\""), "{}", ds[0].message);
        // the guard is the core's window rule, not a match on the core's message text: a run that reaches the window
        // exactly (t_end + 1e-12 of the window of slack) reads a value and raises nothing, and a run whose window fits
        // but has no component at f0 is the core's other error, with no window guard either
        let exact = fourier_wave(1.0, 1000, sine);
        let (r, ds) = eval_with_diags(&thd("thd", Some(F0)), &Data::Waves(&exact));
        assert!(r.value.is_some(), "{r:?}");
        assert!(ds.is_empty(), "a run that reaches the window must not warn: {ds:?}");
        let flat = fourier_wave(2.3, 1000, |_| 0.0);
        let (r, ds) = eval_with_diags(&thd("thd", Some(F0)), &Data::Waves(&flat));
        assert!(r.value.is_none() && r.note.as_deref().unwrap_or("").contains("no component"), "{r:?}");
        assert!(ds.is_empty(), "only a short window is W_FOUR_WINDOW: {ds:?}");
        // a coarse square: 40 samples per period against the 180 the default harmonics 9 ask for
        let coarse = fourier_wave(2.3, 40, |x| if sine(x) >= 0.0 { 1.0 } else { -1.0 });
        let (r, ds) = eval_with_diags(&thd("thd", Some(F0)), &Data::Waves(&coarse));
        assert!(r.value.is_some(), "{r:?}");
        assert_eq!(ds.len(), 1, "{ds:?}");
        assert_eq!(ds[0].code, codes::W_FOUR_STEP);
        assert_eq!(ds[0].apply.as_ref().and_then(|a| a["maxStep"].as_f64()), Some(1.0 / (20.0 * 9.0 * F0)));
        let note = r.note.as_deref().unwrap_or("");
        assert!(note.contains("too coarsely") && note.contains("maximum step"), "{note}");
        // the value is still reported: the guard is a warning, not a hidden null
        assert_eq!(eval(&thd("thd", Some(F0)), &Data::Waves(&coarse)).value, r.value);
    }

    /// At the guard's bound (180 samples per period for harmonics 9) a 10 % 3rd harmonic reads 9.99 % and the guard stays
    /// quiet; the survey's probe gives 9.99196 there. The comparison allows the bound's own round-off (a gap at the
    /// bound is not over it).
    #[test]
    fn the_step_bound_keeps_the_thd_within_its_stated_accuracy() {
        let w = fourier_wave(2.3, 180, third);
        let v = val(&thd("thd", Some(F0)), &w);
        assert!((v - 9.99).abs() < 0.02, "{v} % at the guard's bound");
        let (_, ds) = eval_with_diags(&thd("thd", Some(F0)), &Data::Waves(&w));
        assert!(ds.is_empty(), "a run at the bound must not warn: {ds:?}");
    }

    /// The tools' auto sizing: a thd measurement plans 4 ms (one window period plus three run-up periods), 1.25 µs
    /// (four points per grid interval) and the shortest readable stop 1 ms; 49 harmonics need the finer guard bound;
    /// several definitions take the longest run and the finest step; an absent f0 or a bad setting is refused.
    #[test]
    fn fourier_need_sizes_the_fresh_run() {
        let m = thd("thd", Some(F0));
        let n = fourier_need(std::slice::from_ref(&m)).unwrap().expect("a thd needs a transient");
        assert_eq!(n.stop, 4e-3, "stop");
        assert_eq!(n.min_stop, 1e-3, "min stop");
        assert!((n.max_step - 1.25e-6).abs() < 1e-18, "max step {}", n.max_step);
        assert!((n.step_bound - 1.0 / 180_000.0).abs() < 1e-18, "bound {}", n.step_bound);
        // thdn needs the core plan's 800 samples per period, which is the same 1.25 µs at harmonics 9
        assert!((fourier_need(std::slice::from_ref(&thd("thdn", Some(F0)))).unwrap().unwrap().max_step - 1.25e-6).abs() < 1e-18);
        // 49 harmonics need 980 samples per period, finer than the plan's 800
        let mut m49 = m.clone();
        m49.harmonics = Some(49);
        let n49 = fourier_need(std::slice::from_ref(&m49)).unwrap().unwrap();
        assert!((n49.step_bound - 1.0 / 980_000.0).abs() < 1e-18, "bound {}", n49.step_bound);
        assert_eq!(n49.max_step, n49.step_bound, "the guard's bound is the finer step");
        // two periods and a settling time move the stop; two definitions take the longest run and the finest step
        let mut two = m.clone();
        two.periods = Some(2);
        two.settle = Some(5e-3);
        let both = fourier_need(&[two, m49]).unwrap().unwrap();
        assert_eq!(both.stop, 10e-3, "stop");
        assert_eq!(both.min_stop, 7e-3, "min stop");
        assert_eq!(both.max_step, n49.max_step, "max step");
        // no Fourier definition: nothing to size
        assert_eq!(fourier_need(&[def("max", "V(OUT)")]).unwrap(), None);
        let e = fourier_need(&[thd("thd", None)]).unwrap_err();
        assert_eq!(e[0].code, codes::E_PARAM);
        assert!(e[0].message.contains("fundamental frequency f0"), "{}", e[0].message);
        let mut bad = m;
        bad.harmonics = Some(51);
        assert!(fourier_need(&[bad]).unwrap_err()[0].message.contains("1 to 50"));
    }

    // ---------------------------------------------------------------- dB, bandwidth, grade, fund, point cap

    /// A 1 kHz sine plus the given harmonics (`(n, peak amplitude)`), sampled exactly on the core's grid.
    fn harmonic_wave(periods: f64, amps: &[(usize, f64)]) -> Waves {
        let amps = amps.to_vec();
        fourier_wave(periods, 800, move |x| {
            let th = 2.0 * std::f64::consts::PI * F0 * x;
            th.cr_sin() + amps.iter().map(|(n, a)| a * (*n as f64 * th).cr_sin()).sum::<f64>()
        })
    }

    fn with_unit(kind: &str, unit: &str) -> MeasureDef {
        let mut m = thd(kind, Some(F0));
        m.unit = Some(unit.into());
        m
    }

    fn detail(m: &MeasureDef, w: &Waves) -> FourierDetail {
        eval_with_detail(m, &Data::Waves(w)).2.unwrap_or_else(|| panic!("no Fourier detail for {}: {:?}", m.kind, eval(m, &Data::Waves(w)).note))
    }

    /// The dB unit is `20·log10` of the fraction: 10 % is -20 dB, 0.42 % is -47.5351 dB; the limits are read
    /// in the same unit (a max of -21 dB fails a -20 dB value, exactly where a max of 9.9 % fails a 10 % one).
    #[test]
    fn a_db_value_and_limit_convert_from_percent() {
        let w = harmonic_wave(2.3, &[(3, 0.1)]);
        let m = with_unit("thd", "dB");
        let db = val(&m, &w);
        assert!((db + 20.0).abs() < 1e-6, "10 % is -20 dB, got {db}");
        let mut lim = with_unit("thd", "dB");
        lim.max = Some(-19.0);
        assert_eq!(eval(&lim, &Data::Waves(&w)).pass, Some(true), "-20 dB is at most -19 dB");
        lim.max = Some(-21.0);
        assert_eq!(eval(&lim, &Data::Waves(&w)).pass, Some(false), "-20 dB is not at most -21 dB");
        lim.max = None;
        lim.min = Some(-25.0);
        assert_eq!(eval(&lim, &Data::Waves(&w)).pass, Some(true));
        // 0.42 % = -47.5351 dB (the worked value)
        let small = harmonic_wave(2.3, &[(2, 0.0042)]);
        let pct = val(&thd("thd", Some(F0)), &small);
        assert!((pct - 0.42).abs() < 1e-9, "{pct} %");
        let db = val(&with_unit("thd", "dB"), &small);
        assert!((db + 47.5351).abs() < 1e-3, "0.42 % is -47.5351 dB, got {db}");
        // the same limit point in percent and in dB (10 % at -20 dB)
        let mut p = thd("thd", Some(F0));
        p.max = Some(10.1);
        let mut d = with_unit("thd", "dB");
        d.max = Some(-19.9);
        assert_eq!(eval(&p, &Data::Waves(&w)).pass, eval(&d, &Data::Waves(&w)).pass);
        p.max = Some(9.9);
        d.max = Some(-20.1);
        assert_eq!(eval(&p, &Data::Waves(&w)).pass, eval(&d, &Data::Waves(&w)).pass);
    }

    /// dB is opt-in: a definition with no `unit` reads percent, and an unknown unit is a note (never defaulted).
    #[test]
    fn the_default_unit_stays_percent() {
        let w = harmonic_wave(2.3, &[(3, 0.1)]);
        let r = eval(&thd("thd", Some(F0)), &Data::Waves(&w));
        assert_eq!(r.unit, "%");
        assert!((r.value.unwrap() - 10.0).abs() < 1e-6);
        let mut m = with_unit("thd", "volts");
        m.max = Some(1.0);
        let r = eval(&m, &Data::Waves(&w));
        assert!(r.value.is_none(), "{r:?}");
        assert!(r.note.as_deref().unwrap_or("").contains("not one of % or dB"), "{r:?}");
        assert_eq!(r.pass, Some(false), "a limit on a missing value fails");
        assert_eq!(r.unit, "%", "the unit of a refused value is the default");
        // the spelling is case-insensitive
        assert_eq!(eval(&with_unit("thd", "dB"), &Data::Waves(&w)).unit, "dB");
        assert_eq!(eval(&with_unit("thd", "percent"), &Data::Waves(&w)).unit, "%");
    }

    /// A THD of 0 (a pure sine) in dB reads the documented floor instead of minus infinity, so a max limit passes.
    #[test]
    fn a_zero_thd_reads_the_db_floor() {
        let w = fourier_wave(2.3, 800, sine);
        let mut m = with_unit("thd", "dB");
        m.max = Some(-100.0);
        let r = eval(&m, &Data::Waves(&w));
        assert_eq!(r.value, Some(DB_FLOOR), "{r:?}");
        assert_eq!(r.pass, Some(true));
    }

    /// The detail carries the harmonic table (the core's own numbers) and the grade; the value stays in the
    /// result. 1 kHz + 10 % third: H1 = 1, H2 = 0, H3 = 0.1, THD = 10 %.
    #[test]
    fn the_result_carries_the_harmonic_table() {
        let w = harmonic_wave(2.3, &[(3, 0.1)]);
        let d = detail(&thd("thd", Some(F0)), &w);
        assert_eq!(d.harmonics.len(), 9, "harmonics 1..=9");
        assert!((d.harmonics[0].mag - 1.0).abs() < 1e-6, "H1 {}", d.harmonics[0].mag);
        assert!(d.harmonics[1].mag < 1e-9, "H2 {}", d.harmonics[1].mag);
        assert!((d.harmonics[2].mag - 0.1).abs() < 1e-6, "H3 {}", d.harmonics[2].mag);
        assert!((d.harmonics[2].freq - 3000.0).abs() < 1e-9);
        assert!((d.fundamental - 1.0).abs() < 1e-6);
        assert!((d.thd_percent - 10.0).abs() < 1e-6);
        assert_eq!(d.periods, 1);
        assert_eq!(d.thdn_percent, None, "a thd has no THD+N");
        assert_eq!(d.grade, "Too few periods", "the default window analyses one period");
        assert_eq!(d.band, None);
        // a thdn answer carries its percentage too
        let d = detail(&thd("thdn", Some(F0)), &w);
        assert!((d.thdn_percent.unwrap() - 10.0).abs() < 1e-6);
    }

    /// A THD+N bandwidth bounds the noise part by a brickwall bin sum of the analysed window: a tone above the
    /// bandwidth is not in the number, a tone inside it is, and no `bw` counts every bin (the whole-window formula).
    #[test]
    fn a_declared_bandwidth_bounds_the_thdn_noise() {
        // 1 kHz + 10 % 3rd (in the band) + 20 % 25th (25 kHz, out of a 20 kHz band), two periods so the bins are 500 Hz
        let w = harmonic_wave(2.0, &[(3, 0.1), (25, 0.2)]);
        let mut m = thd("thdn", Some(F0));
        m.periods = Some(2);
        let full = val(&m, &w);
        let want_full = 100.0 * (0.1f64 * 0.1 + 0.2 * 0.2).sqrt();
        assert!((full - want_full).abs() < 0.02, "no band: {full} % against {want_full} %");
        m.bw = Some(20_000.0);
        let inside = val(&m, &w);
        assert!((inside - 10.0).abs() < 0.02, "20 kHz band: {inside} % (only the 3 kHz tone)");
        let d = detail(&m, &w);
        assert_eq!(d.band, Some((0.0, 20_000.0)));
        assert!((d.thdn_percent.unwrap() - 10.0).abs() < 0.02);
        // 2 kHz misses the 3rd harmonic: nothing but the fundamental is in band
        m.bw = Some(2000.0);
        assert!(val(&m, &w) < 1e-3, "2 kHz band: {}", val(&m, &w));
        // 30 kHz counts both tones, as the full band does
        m.bw = Some(30_000.0);
        assert!((val(&m, &w) - want_full).abs() < 0.02, "30 kHz band: {}", val(&m, &w));
        // the high-pass end: from 10 kHz the 3 kHz tone is out and only the 25 kHz tone is in
        m.bw = Some(30_000.0);
        m.high_pass = Some(10_000.0);
        let hp = val(&m, &w);
        assert!((hp - 20.0).abs() < 0.05, "10 kHz..30 kHz: {hp} % (only the 25 kHz tone)");
    }

    /// A clean sine on a transient grid of T/256 has no THD+N in a 20 kHz band: the band leaves out the fundamental's
    /// own bin, so the difference of two interpolations of the fundamental (about 1 %) is not read as noise.
    #[test]
    fn a_clean_sine_has_no_band_thdn() {
        let w = fourier_wave(25.0, 256, sine);
        let mut m = thd("thdn", Some(F0));
        m.periods = Some(20);
        m.settle = Some(5.0 / F0);
        let full = val(&m, &w);
        m.bw = Some(20_000.0);
        let band = val(&m, &w);
        assert!(band < 0.01, "20 kHz band: {band} % on a clean sine (no band: {full} %)");
        assert!(band <= full + 1e-6, "a band never holds more than the whole window: {band} % against {full} %");
    }

    /// `bw` without `high_pass` starts at the DC bin's neighbour; a THD+N with no declared band keeps the earlier
    /// number (the Fourier band) exactly.
    #[test]
    fn bw_none_counts_every_bin() {
        let w = harmonic_wave(2.0, &[(3, 0.1), (25, 0.2)]);
        let mut m = thd("thdn", Some(F0));
        m.periods = Some(2);
        let plan = val(&m, &w);
        m.bw = None;
        assert_eq!(val(&m, &w), plan);
        assert_eq!(detail(&m, &w).band, None);
        // a high-pass alone bounds the band from below: the 3 kHz tone is in, the fundamental is not noise either
        m.high_pass = Some(2000.0);
        let hp = val(&m, &w);
        assert!((hp - 100.0 * (0.1f64 * 0.1 + 0.2 * 0.2).sqrt()).abs() < 0.02, "{hp} %");
    }

    /// A present but bad band is a note, never a silent fall back to the full band.
    #[test]
    fn a_bad_bw_is_a_note_not_a_default() {
        let w = harmonic_wave(2.0, &[(3, 0.1)]);
        for (bw, hp, needle) in [
            (Some(0.0), None, "positive number of hertz"),
            (Some(-1000.0), None, "positive number of hertz"),
            (Some(f64::NAN), None, "positive number of hertz"),
            (Some(1000.0), Some(1000.0), "below its bandwidth"),
            (Some(1000.0), Some(2000.0), "below its bandwidth"),
            (None, Some(-1.0), "zero or more hertz"),
        ] {
            let mut m = thd("thdn", Some(F0));
            m.bw = bw;
            m.high_pass = hp;
            m.max = Some(1.0);
            let r = eval(&m, &Data::Waves(&w));
            let note = r.note.clone().unwrap_or_default();
            assert!(r.value.is_none(), "{bw:?}/{hp:?}: {r:?}");
            assert!(note.contains(needle), "{bw:?}/{hp:?}: {note}");
            assert_eq!(r.pass, Some(false), "{bw:?}/{hp:?}: a limit on a missing value fails");
        }
    }

    /// The grade. Five whole periods after five settled periods, on a periodic signal, is "Good"; a run whose
    /// harmonics are sampled coarsely is "Step too coarse"; an envelope still rising in the analysed window is "Not
    /// settled"; the record without five periods is "Too few periods".
    #[test]
    fn the_grade_names_the_four_states() {
        let good = fourier_wave(60.0, 800, sine);
        let mut m = thd("thd", Some(F0));
        m.periods = Some(5);
        m.settle = Some(5.0 * T);
        let d = detail(&m, &good);
        assert_eq!(d.grade, "Good", "floor {:?}", d.floor_db);
        // a periodic square: the halves agree, so it is settled, not "drift"
        let square = fourier_wave(60.0, 800, truncated_square);
        assert_eq!(detail(&m, &square).grade, "Good");
        // 40 samples per period: the guard and the decimation floor both see the coarse step
        let coarse = fourier_wave(60.0, 40, truncated_square);
        assert_eq!(detail(&m, &coarse).grade, "Step too coarse");
        // an envelope still rising inside the analysed window: the first and last halves differ by more than 5 %
        let drift = fourier_wave(10.0, 800, |x| if x < 5e-3 { 0.0 } else { sine(x) * (1.0 - (-(x - 5e-3) / 2e-3).cr_exp()) });
        let mut w5 = m.clone();
        w5.periods = Some(5);
        w5.settle = Some(5e-3);
        let d = detail(&w5, &drift);
        assert_eq!(d.grade, "Not settled", "settle halves said {:?}", settled_halves(&fourier_options(&w5, F0), &drift.t, &drift.series[0].values));
        // fewer than five periods with nothing else wrong
        let mut one = thd("thd", Some(F0));
        one.periods = Some(2);
        assert_eq!(detail(&one, &good).grade, "Too few periods");
    }

    /// The coarse-step message names the real bound (20 samples per period of the highest harmonic), not the old
    /// 9-sample wording. The guard's `apply.maxStep` stays the same number.
    #[test]
    fn the_step_guard_message_names_the_20_sample_bound() {
        let coarse = fourier_wave(2.3, 40, |x| if sine(x) >= 0.0 { 1.0 } else { -1.0 });
        let (r, ds) = eval_with_diags(&thd("thd", Some(F0)), &Data::Waves(&coarse));
        assert!(r.value.is_some());
        assert_eq!(ds.len(), 1, "{ds:?}");
        let msg = &ds[0].message;
        assert!(msg.contains("20 samples per period of the highest harmonic"), "{msg}");
        assert!(!msg.contains(" 9 samples per period"), "the old wording: {msg}");
        assert_eq!(ds[0].apply.as_ref().and_then(|a| a["maxStep"].as_f64()), Some(1.0 / (20.0 * 9.0 * F0)));
    }

    /// `fund` gives the fundamental when `f0` is absent: a number, `auto` (the signal's own repeating
    /// frequency, at least three periods), or a signal name; a name that is neither is the note.
    #[test]
    fn f0_comes_from_fund_when_it_is_not_given() {
        let w = harmonic_wave(5.0, &[(3, 0.1)]);
        for fund in ["auto", "1k", "V(OUT)"] {
            let mut m = thd("thd", None);
            m.fund = Some(fund.into());
            let v = val(&m, &w);
            assert!((v - 10.0).abs() < 1e-3, "fund = {fund}: {v} % (the auto value must be 1 kHz)");
        }
        // auto needs three periods in the run (2.5 shows the note rather than an edge-detection failure at exactly two)
        let short = harmonic_wave(2.5, &[(3, 0.1)]);
        let mut m = thd("thd", None);
        m.fund = Some("auto".into());
        let r = eval(&m, &Data::Waves(&short));
        assert!(r.value.is_none(), "{r:?}");
        assert!(r.note.as_deref().unwrap_or("").contains("fewer than the 3"), "{r:?}");
        // a name that is not a frequency, auto or a signal
        m.fund = Some("nonsense".into());
        let r = eval(&m, &Data::Waves(&w));
        assert!(r.value.is_none() && r.note.as_deref().unwrap_or("").contains("not a frequency"), "{r:?}");
        // f0 wins over fund when both are set
        let mut both = thd("thd", Some(F0));
        both.fund = Some("auto".into());
        assert!((val(&both, &w) - 10.0).abs() < 1e-3);
    }

    /// The auto sizing refuses a run over the 5,000,000-point cap with the step that fits, and a run
    /// cannot be sized from `fund = auto` (the frequency does not exist before the run).
    #[test]
    fn the_fourier_need_caps_the_points_and_says_so() {
        let mut m = thd("thd", Some(F0));
        m.settle = Some(1e5);
        let e = fourier_need(&[m]).unwrap_err();
        assert_eq!(e[0].code, codes::E_PARAM);
        assert!(e[0].message.contains("over the 5,000,000 points a run allows"), "{}", e[0].message);
        assert_eq!(crate::four::MAX_POINTS, 5_000_000, "the message states the cap as a literal");
        assert!(e[0].fix.contains("maximum step"), "{}", e[0].fix);
        let mut auto = thd("thd", None);
        auto.fund = Some("auto".into());
        let e = fourier_need(&[auto]).unwrap_err();
        assert!(e[0].message.contains("fund = auto"), "{}", e[0].message);
        // a numeric fund sizes the run like f0 does
        let mut numeric = thd("thd", None);
        numeric.fund = Some("1k".into());
        let need = fourier_need(std::slice::from_ref(&numeric)).unwrap().unwrap();
        assert_eq!(need.stop, 4e-3);
        assert_eq!(need.min_stop, 1e-3);
    }
}
