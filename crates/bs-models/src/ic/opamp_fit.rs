//! The live-view fits of op-amps and comparators: the error limits, the fit sentence and the fits themselves.
//!
//! A fit runs the engine's behavioural part on the benches the vendor model was measured on and corrects each parameter
//! from its own measurement until the figures agree. Every measured figure counts in the score (the sum of the squared
//! errors, each over its limit), so a figure that cannot be met does not keep the others from being corrected.

use super::*;

/// Op-amp / comparator limits (open-loop gain 3 dB, crossing and gain-bandwidth product 10 %, phase margin 10 deg, slew
/// 15 %, supply current 20 %, offset 0.5 mV, CMRR and PSRR 6 dB at 1 kHz; output swing 100 mV or 5 % of the supply;
/// comparator delay 25 %, output levels 5 % of the supply). `Fit::norm` holds each measurement's error divided by its
/// limit (1.0 = at the limit); bias current, output current and output resistance are fitted and reported in
/// `Fit::err` / the fit sentence, and have no limit set.
pub const OPAMP_LIMIT_A0_DB: f64 = 3.0;
pub const OPAMP_LIMIT_GBW: f64 = 0.10;
pub const OPAMP_LIMIT_PM_DEG: f64 = 10.0;
pub const OPAMP_LIMIT_SLEW: f64 = 0.15;
pub const OPAMP_LIMIT_IQ: f64 = 0.20;
pub const OPAMP_LIMIT_VOS_V: f64 = 0.5e-3;
pub const OPAMP_LIMIT_CMRR_DB: f64 = 6.0;
pub const OPAMP_LIMIT_PSRR_DB: f64 = 6.0;
pub const COMPARATOR_LIMIT_TPD: f64 = 0.25;
pub const COMPARATOR_LIMIT_LEVEL: f64 = 0.05;
/// The existing `comparator_ok` gate: the switching threshold within 100 mV of the reference.
pub const COMPARATOR_LIMIT_VTH: f64 = 0.1;
/// Errors above this are named in the fit sentence for the figures that have no limit.
const NAMED_ERROR: f64 = 0.10;
/// The most a figure of the single-pole fit may get worse when the full fit replaces it.
const NO_WORSE: f64 = 0.02;

type Values = BTreeMap<String, f64>;

/// Output-swing error limit: 100 mV, or 5 % of the supply span when that is larger.
pub fn swing_limit(vp: f64, vn: f64) -> f64 {
    (0.05 * (vp - vn).abs()).max(0.1)
}

/// The figures with a limit: norm key, label, limit in the unit the text gives, that unit. `swing` has a limit that
/// depends on the supply (its error in V is `Fit::err["swing_v"]`).
const FIGURES: [(&str, &str, f64, &str); 13] = [
    ("a0_db", "open-loop gain", 3.0, "dB"),
    ("gbw", "unity-gain crossing", 10.0, "%"),
    ("gbw_lf", "gain-bandwidth", 10.0, "%"),
    ("pm_deg", "phase margin", 10.0, "deg"),
    ("slew", "slew rate", 15.0, "%"),
    ("iq", "supply current", 20.0, "%"),
    ("vos_v", "offset", 0.5, "mV"),
    ("cmrr_db", "common-mode rejection", 6.0, "dB"),
    ("psrr_db", "supply rejection", 6.0, "dB"),
    ("tpd", "delay", 25.0, "%"),
    ("vth", "threshold", 100.0, "mV"),
    ("voh", "output high", 5.0, "% of the supply"),
    ("vol", "output low", 5.0, "% of the supply"),
];

/// A figure's error with its name and unit, `gain-bandwidth 3.3 %`.
fn figure_error(f: &Fit, key: &str, ratio: f64) -> String {
    if key == "swing" {
        return format!("output swing {:.0} mV", f.err.get("swing_v").copied().unwrap_or(0.0) * 1e3);
    }
    if !matches!(f.ty.as_str(), "opamp" | "comparator") {
        return format!("{} {:.0} %", discrete::figure_name(key), ratio * FIGURE_LIMIT * 100.0);
    }
    match FIGURES.iter().find(|r| r.0 == key) {
        Some((_, label, limit, unit)) => format!("{label} {:.1} {unit}", ratio * limit),
        None => format!("{key} {ratio:.1}x its limit"),
    }
}

fn worst_figure(f: &Fit) -> Option<(&str, f64)> {
    f.norm.iter().filter(|(_, v)| v.is_finite()).max_by(|a, b| a.1.total_cmp(b.1)).map(|(k, v)| (k.as_str(), *v))
}

/// What a fit's user reads: the figure with the largest error against its limit, by name, and the largest error above
/// 10 % among the figures without a limit.
pub fn fit_sentence(f: &Fit) -> String {
    let Some((key, ratio)) = worst_figure(f) else {
        return format!("Behavioural fit from the vendor subcircuit benches. Largest measurement error {:.1} %.", f.max_err * 100.0);
    };
    let mut s = if ratio < 0.005 { "All errors under 1 % of their limits.".to_string() } else { format!("Largest error: {}.", figure_error(f, key, ratio)) };
    let free = [("isc", "Short-circuit current"), ("ib", "Input bias current"), ("zout", "Output resistance")];
    let worst = free.iter().filter_map(|(k, label)| f.err.get(*k).map(|e| (*label, *e))).filter(|(_, e)| *e > NAMED_ERROR).max_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((label, e)) = worst {
        s.push_str(&format!(" {label} {:.0} % off.", e * 100.0));
    }
    s
}

/// The errors of a fit that is over its limits, for the record's long `detail` text: every figure over its limit with
/// the measured error, its unit and the ratio to the limit (1.0 = at the limit).
pub fn over_limit_detail(f: &Fit) -> String {
    let mut over: Vec<(&String, f64)> = f.norm.iter().filter(|(_, v)| **v > 1.0).map(|(k, v)| (k, *v)).collect();
    over.sort_by(|a, b| b.1.total_cmp(&a.1));
    let items: Vec<String> = over.iter().map(|(k, ratio)| format!("{} ({ratio:.1}x the limit)", figure_error(f, k, *ratio))).collect();
    format!("Over the limit: {}.", items.join("; "))
}

/// A vendor phase margin as the angle it is: the phase at the crossing can be read one turn off.
fn wrapped_pm(pm: f64) -> f64 {
    let x = (pm + 180.0).rem_euclid(360.0) - 180.0;
    if x == -180.0 { 180.0 } else { x }
}

/// The error ratios of an op-amp fit: the engine's measurements against the vendor's, each divided by its limit
/// (1.0 = at the limit). Only measurements both sides have are judged.
pub(super) fn opamp_norm(o: &Values, v: &Values, vp: f64, vn: f64) -> Values {
    let mut n = Values::new();
    let both = |k: &str| Some((*o.get(k)?, *v.get(k)?));
    let mut rel = |key: &str, limit: f64, most: f64| {
        if let Some((a, b)) = both(key).filter(|(_, b)| *b > 0.0 && *b <= most) {
            n.insert(key.into(), (a - b).abs() / b / limit);
        }
    };
    rel("gbw", OPAMP_LIMIT_GBW, f64::INFINITY);
    rel("gbw_lf", OPAMP_LIMIT_GBW, f64::INFINITY);
    // above 50 GV/s the vendor model does not limit slew (the transient bench reads its timestep): not judged
    rel("slew", OPAMP_LIMIT_SLEW, 5e10);
    rel("iq", OPAMP_LIMIT_IQ, f64::INFINITY);
    let mut abs = |key: &str, name: &str, limit: f64| {
        if let Some((a, b)) = both(key) {
            n.insert(name.into(), (a - b).abs() / limit);
        }
    };
    abs("a0_db", "a0_db", OPAMP_LIMIT_A0_DB);
    abs("vos", "vos_v", OPAMP_LIMIT_VOS_V);
    abs("cmrr_db", "cmrr_db", OPAMP_LIMIT_CMRR_DB);
    abs("psrr_db", "psrr_db", OPAMP_LIMIT_PSRR_DB);
    if let Some((a, b)) = both("pm") {
        n.insert("pm_deg".into(), wrapped_pm(a - b).abs() / OPAMP_LIMIT_PM_DEG);
    }
    if let (Some((omx, vmx)), Some((omn, vmn))) = (both("vout_max"), both("vout_min")) {
        n.insert("swing".into(), (omx - vmx).abs().max((omn - vmn).abs()) / swing_limit(vp, vn));
    }
    n
}

/// The error ratios of a comparator fit: delay (25 %), output levels (5 % of the supply span) and the existing
/// threshold gate (100 mV).
pub(super) fn comparator_norm(o: &Values, v: &Values, vp: f64, vn: f64) -> Values {
    let mut n = Values::new();
    let both = |k: &str| Some((*o.get(k)?, *v.get(k)?));
    let level = COMPARATOR_LIMIT_LEVEL * (vp - vn).abs().max(0.1);
    if let Some((a, b)) = both("tpd").filter(|(_, b)| *b > 0.0) {
        n.insert("tpd".into(), (a - b).abs() / b / COMPARATOR_LIMIT_TPD);
    }
    for (k, limit) in [("voh", level), ("vol", level), ("vth", COMPARATOR_LIMIT_VTH)] {
        if let Some((a, b)) = both(k) {
            n.insert(k.into(), (a - b).abs() / limit);
        }
    }
    n
}

/// One set of parameters run on the benches: what the engine measured, the error ratios and the score.
#[derive(Clone)]
struct Try {
    q: Values,
    o: Values,
    norm: Values,
    score: f64,
}

/// The sum of the squared ratios; one hopeless figure counts at most 100.
fn score(norm: &Values, free: &[f64]) -> f64 {
    norm.values().chain(free).map(|x| if x.is_finite() { x.min(10.0) } else { 10.0 }).map(|x| x * x).sum()
}

/// Is any figure of `new` more than `NO_WORSE` further off than in `base`? Only figures both have.
fn worse(new: &Values, base: &Values) -> bool {
    base.iter().any(|(k, b)| new.get(k).is_some_and(|n| !(*n <= b + NO_WORSE)))
}

/// Correct the parameters from the measurements until nothing gets better: `correct(cur, state, step)` gives the next
/// parameters and its own next state, `step` (1 = the full correction) is halved when a correction makes the score worse.
fn refine<S: Clone>(start: Try, state: S, run: &dyn Fn(Values) -> Option<Try>, correct: &dyn Fn(&Try, &S, f64) -> (Values, S)) -> Try {
    let (mut best, mut st, mut step) = (start, state, 1.0f64);
    for _ in 0..14 {
        if best.score < 1e-5 {
            break;
        }
        let (q, next) = correct(&best, &st, step);
        match run(q) {
            Some(t) if t.score < best.score * 0.999 => {
                best = t;
                st = next;
                step = (step * 1.5).min(1.0);
            }
            _ => step *= 0.5,
        }
        if step < 0.1 {
            break;
        }
    }
    best
}

// ------------------------------------------------------------------------------------------------ op-amp

/// The open-loop response near the crossing: the crossing, the gain-bandwidth product well below it and the phase
/// margin (none: not measured).
#[derive(Clone, Copy, Debug)]
struct LoopTarget {
    fc: f64,
    lf: f64,
    pm: Option<f64>,
    /// a zero in the left half plane is at hand ([`Cfa`])
    lead: bool,
}

/// A current-feedback amplifier: a buffer from the non-inverting to the inverting input behind `rinn` ohm, and an op-amp
/// that reads the current through it. The loop gain then depends on the feedback resistor alone, as in the part; `rf` is
/// the resistor the part was read with.
#[derive(Clone, Copy, Debug)]
pub struct Cfa {
    pub rinn: f64,
    pub rf: f64,
}

impl Cfa {
    /// The live record on the part's pins (in+, in-, out, v+, v- as pin indices of `n` pins). `q`: the op-amp's
    /// parameters with the loop gain at `rf`, and `fz1` and `fp3`, the zero and the pole an inductance with a resistor across
    /// it gives behind `rinn`.
    pub fn record(&self, q: &Values, pins: &[usize], n: usize) -> Option<serde_json::Value> {
        let &[ip, im, out, vp, vn] = pins else { return None };
        let mut p = q.clone();
        let zero = p.remove("fz1").zip(p.remove("fp3")).filter(|(z, f)| f > z);
        let ib = p.remove("ib");
        let k = (self.rf + self.rinn) / self.rinn;
        for key in ["gbw", "gain"] {
            if let Some(v) = p.get_mut(key) {
                *v *= k;
            }
        }
        // input-referred errors of the loop: the op-amp sees 1 / k of the difference
        if let Some(v) = p.get_mut("vos") {
            *v /= k;
        }
        if let Some(v) = p.get_mut("psrr_db") {
            *v += 20.0 * k.log10();
        }
        let nodes = if zero.is_some() { 2 } else { 1 };
        let (b, gnd) = (n, n + nodes);
        let r_end = if zero.is_some() { n + 1 } else { im };
        let mut units = vec![
            json!({ "type": "vcvs", "p": { "gain": 1 }, "pins": [b, gnd, ip, gnd] }),
            json!({ "type": "res", "p": { "r": self.rinn }, "pins": [b, r_end] }),
        ];
        if let Some((z, f)) = zero {
            let r = self.rinn * (f / z - 1.0);
            units.push(json!({ "type": "res", "p": { "r": r }, "pins": [r_end, im] }));
            units.push(json!({ "type": "ind", "p": { "l": r / (2.0 * std::f64::consts::PI * f) }, "pins": [r_end, im] }));
        }
        units.push(json!({ "type": "opamp", "variant": "5pin", "p": p, "pins": [b, im, out, vp, vn] }));
        if let Some(i) = ib {
            units.push(json!({ "type": "idc", "p": { "i": i }, "pins": [gnd, ip] }));
        }
        Some(json!({ "type": "multi", "nodes": nodes, "p": {}, "units": units }))
    }
}

/// Rise time of the step bench's input.
pub const STEP_EDGE: f64 = 1e-9;

/// The step bench with another rise time.
pub fn with_edge(mut b: Bench, edge: f64) -> Bench {
    for e in &mut b.els {
        if let El::V { src: Src::Pulse { tr, .. }, .. } = e {
            *tr = edge;
        }
    }
    b
}

/// The rise time a step bench needs: a slew above half the rate of its own input edge says nothing about the part
/// (THS3491: 4.4 V/ns read with an edge of 2 V/ns), so that part gets an edge ten times as fast.
pub fn edge_for(slew: f64, vs: f64) -> f64 {
    if slew > 0.5 * vs.min(2.0) / STEP_EDGE { 0.1 * STEP_EDGE } else { STEP_EDGE }
}

/// The open-loop bench with 1 kOhm between the feedback and the inverting pin.
pub fn resistor_in_loop(mut b: Bench) -> Bench {
    for e in &mut b.els {
        if let El::Dut { nodes } = e {
            for n in nodes.iter_mut().filter(|n| *n == "bsinn") {
                *n = "bsfb".into();
            }
        }
    }
    b.els.push(El::R { name: "RFB".into(), a: "bsinn".into(), b: "bsfb".into(), r: 1e3 });
    b.ana = Ana::Ac { f1: 0.1, f2: 1e11, ppd: 20 };
    b
}

/// The engine op-amp's `gbw`, `fp2` and `fz2` that put the loop on the target. With L(jf) = gbw / jf (1 + jf/fz2) /
/// (1 + jf/fp2), g = lf / fc, x = fc / fp2, y = fc / fz2 and the lag d = 90 deg - pm: |L(fc)| = 1 asks for
/// g cos(atan x) = cos(atan x - d), so x = (g - cos d) / sin d and y = tan(atan x - d). A crossing below the product is
/// a pole, more lag than that pole gives is a zero in the right half plane (y < 0).
fn loop_params(t: &LoopTarget) -> (f64, Option<f64>, Option<f64>) {
    let g = t.lf / t.fc;
    let pole_only = |g: f64| if g > 1.0005 { (t.lf, Some(t.fc / (g * g - 1.0).sqrt()), None) } else { ((t.lf * t.fc).sqrt(), None, None) };
    let Some(pm) = t.pm else { return pole_only(g) };
    let d = (90.0 - pm).to_radians();
    if d.abs() < 2e-3 {
        return pole_only(g);
    }
    let x = (g - d.cos()) / d.sin();
    if d > 0.0 && d < 1.5 && x < 0.03 {
        // the gain rises towards the crossing and the phase lags: a zero alone, with the crossing and the phase right. Its
        // pole stays 30 times up: further up, the operating point of the mixed stage is lost to rounding
        let x = 0.03f64;
        let y = (x.atan() - d).tan();
        return (t.fc * (1.0 + x * x).sqrt() / (1.0 + y * y).sqrt(), Some(t.fc / x), Some(t.fc / y));
    }
    let lag = x.atan() - d;
    if x.is_finite() && x > 1e-4 && lag.abs() < 1.565 {
        let y = lag.tan();
        return (t.lf, Some(t.fc / x), (y.abs() > 1e-3).then(|| t.fc / y));
    }
    pole_only(g)
}

/// The loop of [`Cfa`] where the gain falls by less than a pole and the margin ask for: L(jf) = gbw / jf (1 + jf/fz1)
/// (1 + jf/fz2) / (1 + jf/fp)^2 through the three figures, as (gbw, fp, fz1, fz2); the product is read at a tenth of the
/// crossing, as on the vendor's model. Of the poles that do, with the zero no lower than a fifth of the crossing, the one
/// whose loop stays furthest from -1 above the crossing. None: no such loop.
fn lead_loop(t: &LoopTarget) -> Option<(f64, f64, f64, f64)> {
    let (g, d) = (t.lf / t.fc, (90.0 - t.pm?).to_radians());
    let edge = std::f64::consts::FRAC_PI_2 - 1e-3;
    let mut best: Option<(f64, [f64; 4])> = None;
    for i in 0..45 {
        let x = 0.05 * 1.1f64.powi(i);
        // the other zero's part, from the phase at the crossing (positive: right half plane)
        let right = |u: f64| (d + u.atan() - 2.0 * x.atan()).tan();
        let size = |f: f64, u: f64| (right(u) * f).hypot(1.0) * (u * f).hypot(1.0) / (1.0 + (x * f).powi(2));
        let ratio = |u: f64| g * size(1.0, u) / size(0.1, u);
        let (mut lo, mut hi) = (x.max((2.0 * x.atan() - d).clamp(0.0, edge).tan()), (edge - d + 2.0 * x.atan()).min(edge).tan().min(5.0));
        if !(hi > lo) || ratio(lo) > 1.0 || ratio(hi) < 1.0 {
            continue;
        }
        for _ in 0..60 {
            let u = 0.5 * (lo + hi);
            if ratio(u) < 1.0 { lo = u } else { hi = u }
        }
        let (u, a) = (lo, right(lo));
        let k = 1.0 / size(1.0, u);
        let distance = (0..100)
            .map(|n| {
                let f = 1.05f64.powi(n);
                let m = k / f * size(f, u);
                let ph = (u * f).atan() - (a * f).atan() - 2.0 * (x * f).atan() - std::f64::consts::FRAC_PI_2;
                if ph < -std::f64::consts::PI && m >= 1.0 { 0.0 } else { (1.0 + m * ph.cos()).hypot(m * ph.sin()) }
            })
            .fold(f64::INFINITY, f64::min);
        if distance > 0.15 && best.is_none_or(|b| distance > b.0) {
            best = Some((distance, [k * t.fc, t.fc / x, t.fc / u, if a.abs() < 1e-4 { f64::INFINITY } else { -t.fc / a }]));
        }
    }
    best.map(|(_, [k, p, z1, z2])| (k, p, z1, z2))
}

fn set_loop(q: &mut Values, t: &LoopTarget) {
    let (mut gbw, mut fp2, mut fz2) = loop_params(t);
    let (mut fz1, mut fp3) = (None, None);
    // the pole and zero of the op-amp alone meet the crossing and the margin, not the product
    if let Some((k, p, z1, z2)) = (t.lead && (gbw / t.lf - 1.0).abs() > 0.01).then(|| lead_loop(t)).flatten() {
        (gbw, fp2, fz2, fz1, fp3) = (k, Some(p), Some(z2).filter(|z| z.is_finite()), Some(z1), Some(p));
    }
    q.remove("pm");
    q.insert("gbw".into(), gbw);
    for (k, v) in [("fp2", fp2), ("fz2", fz2), ("fz1", fz1), ("fp3", fp3)] {
        match v {
            Some(v) => q.insert(k.into(), v),
            None => q.remove(k),
        };
    }
}

/// The benches of one fit: the engine op-amp is run on them as the vendor model was.
struct OpampRig<'a> {
    benches: Vec<Bench>,
    m: &'a Values,
    vp: f64,
    vn: f64,
    cm: f64,
    cfa: Option<Cfa>,
}

impl OpampRig<'_> {
    /// The four device-class benches must run; the three extra ones (CMRR, PSRR, output current) leave only their own
    /// figure out when they fail.
    fn measure(&self, q: &Values) -> Option<Values> {
        let mut plots: Vec<Plot> = vec![Plot::default(); self.benches.len().max(4)];
        for (i, b) in self.benches.iter().enumerate() {
            let t0 = std::time::Instant::now();
            let run = match &self.cfa {
                Some(c) => engine_record_bench(b, &c.record(q, &[0, 1, 2, 3, 4], 5)?),
                None => engine_bench(b, "opamp", Some("5pin"), q, &[0, 1, 2, 3, 4]),
            };
            if t0.elapsed().as_millis() > 1000 {
                opamp_debug(&format!("engine bench {} took {} ms", b.name, t0.elapsed().as_millis()));
            }
            match run {
                Ok(Some(p)) => plots[i] = p,
                Ok(None) => {}
                Err(e) => {
                    opamp_debug(&format!("op-amp engine bench {} failed: {e}", b.name));
                    if i < 4 {
                        return None;
                    }
                }
            }
        }
        Some(opamp_measures_full(&plots, self.vp, self.vn, self.cm))
    }
    fn run(&self, q: Values) -> Option<Try> {
        let o = self.measure(&q)?;
        let norm = opamp_norm(&o, self.m, self.vp, self.vn);
        let free: Vec<f64> = [("isc", 1e-9, 0.4), ("ib", 1e-12, 0.4), ("zout", 1.0, 1.0)]
            .iter()
            .filter_map(|(k, floor, unit)| Some(rel_err(*o.get(*k)?, *self.m.get(*k)?, *floor) / unit))
            .collect();
        let score = score(&norm, &free);
        Some(Try { q, o, norm, score })
    }
    /// The figures the single-pole fit was judged on, as relative errors (the headroom as a fraction of the supply).
    fn figures(&self, o: &Values) -> Values {
        let mut e = Values::new();
        for (k, floor) in OPAMP_FLOORS {
            if let (Some(a), Some(b)) = (o.get(k), self.m.get(k)) {
                e.insert(k.into(), rel_err(*a, *b, floor));
            }
        }
        if let (Some(a), Some(b)) = (o.get("headroom"), self.m.get("headroom")) {
            e.insert("headroom".into(), (a - b).abs() / (self.vp - self.vn));
        }
        e
    }
}

const OPAMP_FLOORS: [(&str, f64); 6] = [("vos", 1e-3), ("gbw", 1.0), ("gbw_lf", 1.0), ("slew", 1.0), ("a0_db", 1.0), ("iq", 1e-6)];

/// The single-pole fit with its one correction pass, and the second pole where the vendor's crossing lies below its
/// -20 dB/decade product. The full fit replaces it only when no figure gets worse (`fit_opamp_core`).
fn plain_opamp(rig: &OpampRig) -> Option<Try> {
    let m = rig.m;
    let gbw = *m.get("gbw")?;
    let mut f = Map::new();
    f.insert("gbw".into(), json!(gbw));
    f.insert("slew".into(), json!(m.get("slew").copied().unwrap_or(gbw * 0.5)));
    if let Some(a) = m.get("a0_db") {
        f.insert("avol_db".into(), json!(a));
    }
    f.insert("vos".into(), json!(m.get("vos").copied().unwrap_or(0.0)));
    f.insert("rail".into(), json!(m.get("headroom").copied().unwrap_or(0.0).max(0.0)));
    f.insert("iq".into(), json!(m.get("iq").copied().unwrap_or(1e-3).max(1e-9)));
    f.insert("rout".into(), json!(m.get("zout").copied().unwrap_or(50.0).clamp(0.01, 1e6)));
    let (_, _, params) = qm("opamp", f)?;
    let mut best = rig.run(params)?;
    let worst = |o: &Values, keys: &[&str]| keys.iter().filter_map(|k| Some(rel_err(*o.get(*k)?, *m.get(*k)?, 1.0))).fold(0.0, f64::max);
    let mut q = best.q.clone();
    for k in ["gbw", "slew"] {
        if let (Some(a), Some(b), Some(v)) = (best.o.get(k), m.get(k), best.q.get(k)) {
            if *a > 0.0 && b.is_finite() && *b > 0.0 {
                q.insert(k.into(), v * (b / a).clamp(0.2, 5.0));
            }
        }
    }
    if let (Some(a), Some(b), Some(r)) = (best.o.get("headroom"), m.get("headroom"), best.q.get("rail")) {
        q.insert("rail".into(), (r + (b - a)).max(0.0));
    }
    if let Some(t) = rig.run(q) {
        if worst(&t.o, &["gbw", "slew"]) < worst(&best.o, &["gbw", "slew"]) {
            best = t;
        }
    }
    if let (Some(glf), Some(fc), Some(g)) = (m.get("gbw_lf"), m.get("gbw"), best.q.get("gbw")) {
        let r = glf / fc;
        if r > 1.03 && r < 10.0 {
            let gnew = g * r;
            let pm = 90.0 - (gnew * (r * r - 1.0).sqrt() / fc).atan().to_degrees();
            if (1.0..=89.0).contains(&pm) {
                let mut q = best.q.clone();
                q.insert("gbw".into(), gnew);
                q.insert("pm".into(), pm);
                let keys = ["gbw", "slew", "gbw_lf"];
                if let Some(t) = rig.run(q).filter(|t| worst(&t.o, &keys) < worst(&best.o, &keys)) {
                    best = t;
                }
            }
        }
    }
    Some(best)
}

fn ratio(db: f64) -> f64 {
    10f64.powf(-db / 20.0)
}

/// The common-mode term's part in the supply rejection bench.
fn half_cm(q: &Values) -> f64 {
    q.get("cmrr_db").map_or(0.0, |x| 0.5 * ratio(*x))
}

/// The next parameters from what `t` measured: every figure corrects the parameter that sets it.
fn correct_opamp(t: &Try, m: &Values, target: Option<&LoopTarget>, step: f64) -> (Values, Option<LoopTarget>) {
    let (q0, o) = (&t.q, &t.o);
    let mut q = q0.clone();
    let both = |k: &str| Some((*o.get(k)?, *m.get(k)?)).filter(|(a, b)| a.is_finite() && b.is_finite());
    let factor = |k: &str| both(k).filter(|(a, b)| *a > 0.0 && *b > 0.0).map(|(a, b)| (b / a).clamp(0.2, 5.0).powf(step));
    for (key, param) in [("iq", "iq"), ("ib", "ib"), ("isc", "isc"), ("slew", "slew"), ("zout", "rout")] {
        if let (Some(f), Some(v)) = (factor(key), q0.get(param)) {
            let mut v = v * f;
            if param == "slew" {
                // a step limited by the bandwidth does not answer to the slew rate: stay near the measured one
                let s = m["slew"];
                v = v.clamp(0.05 * s, 20.0 * s);
            }
            if param == "rout" {
                v = v.clamp(0.01, rout_limit(m));
            }
            q.insert(param.into(), v);
        }
    }
    if let (Some((a, b)), Some(v)) = (both("a0_db"), q0.get("gain")) {
        q.insert("gain".into(), v * 10f64.powf(step * (b - a) / 20.0));
    }
    if let (Some((a, b)), Some(v)) = (both("vos"), q0.get("vos")) {
        q.insert("vos".into(), v + step * (b - a));
    }
    if let (Some((a, b)), Some(v)) = (both("cmrr_db"), q0.get("cmrr_db")) {
        q.insert("cmrr_db".into(), v + step * (b - a));
    }
    if let (Some((a, b)), Some(v)) = (both("psrr_db"), q0.get("psrr_db")) {
        // the bench reads the supply term less half the common-mode one (mid-supply moves by half): correct the term, not
        // the dB, towards the side where the supply term is the larger
        let s = ratio(*v);
        let read = if s < half_cm(q0) { -ratio(a) } else { ratio(a) };
        let n = s + step * (ratio(b) - read);
        q.insert("psrr_db".into(), -20.0 * n.max(1e-12).log10());
    }
    for (key, rail, sign) in [("vout_max", "rail_hi", 1.0), ("vout_min", "rail_lo", -1.0)] {
        if let (Some((a, b)), Some(v)) = (both(key), q0.get(rail)) {
            q.insert(rail.into(), (v + step * sign * (a - b)).max(0.0));
        }
    }
    let target = target.map(|t| {
        let mut n = *t;
        n.fc *= factor("gbw").unwrap_or(1.0);
        n.lf *= factor("gbw_lf").unwrap_or(1.0);
        if let (Some(pm), Some((a, b))) = (n.pm.as_mut(), both("pm")) {
            *pm = (*pm + step * wrapped_pm(b - a)).clamp(-89.0, 179.0);
        }
        set_loop(&mut q, &n);
        n
    });
    (q, target)
}

/// The largest output resistance that still lets the output reach the vendor's short-circuit current: the engine's
/// output voltage stops at the rails before its output resistance.
fn rout_limit(m: &Values) -> f64 {
    match (m.get("isc"), m.get("vout_max"), m.get("vout_min")) {
        (Some(i), Some(a), Some(b)) if *i > 0.0 && *a > 0.0 && *b < 0.0 => (0.5 * a.min(-b) / i).clamp(0.05, 1e6),
        _ => 1e6,
    }
}

/// Fit an op-amp to the vendor measurements `m` (from `opamp_measures_full`), on the supply `vp`/`vn` the vendor was
/// benched on, with the follower input bias `cm` and feedback resistor `rf` (0: voltage feedback; the resistor of a
/// current-feedback follower otherwise). Returns the fit with `err` (relative errors, plus absolute keys in their own
/// unit), `norm` (each error divided by its limit) and `max_err` (the largest relative error of the figures with a limit).
pub fn fit_opamp_at(m: &Values, roles: &[&str], vp: f64, vn: f64, cm: f64, t_step: f64, rf: f64) -> Option<Fit> {
    fit_opamp_at_fmax(m, roles, vp, vn, cm, t_step, rf, 1e9)
}

/// `fit_opamp_at` with the open-loop AC sweep running to `f_max` Hz instead of 1 GHz (a high-speed amplifier whose
/// unity-gain crossing lies above 1 GHz; the vendor's `m` must have been measured on the same sweep).
#[allow(clippy::too_many_arguments)]
pub fn fit_opamp_at_fmax(m: &Values, roles: &[&str], vp: f64, vn: f64, cm: f64, t_step: f64, rf: f64, f_max: f64) -> Option<Fit> {
    fit_opamp_as(m, roles, (vp, vn, cm), (t_step, STEP_EDGE), rf, f_max, None)
}

/// `fit_opamp_at_fmax` on [`Cfa::record`] where `cfa` is given: `gbw`, `gbw_lf`, `pm` and `a0_db` of `m` are those of
/// the loop with `cfa.rf`, and the fit's parameters are the ones that record takes. `edge`: the rise time of the step.
pub fn fit_opamp_as(m: &Values, roles: &[&str], (vp, vn, cm): (f64, f64, f64), (t_step, edge): (f64, f64), rf: f64, f_max: f64, cfa: Option<Cfa>) -> Option<Fit> {
    opamp_debug(&format!("fit_opamp {vp}/{vn} roles {roles:?} cm {cm:.3} rf {rf:.0} m {m:?}"));
    let gbw_v = *m.get("gbw")?;
    let a0_v = *m.get("a0_db")?;
    // a fixed-gain / instrumentation amplifier (open-loop gain under 100 V/V, 40 dB) is not an op-amp: the same gate
    // `sanitize_fit` applies (gain under 100 -> accurate-only)
    if !(gbw_v.is_finite() && gbw_v > 0.0 && a0_v.is_finite() && a0_v >= 40.0) {
        return None;
    }
    // engine pins: in+, in-, out, v+, v- (a closed-loop buffer has no inverting pin: its stand-in is a follower with
    // the inverting input mapped onto the output pin)
    let pinmap = {
        let g = |r: &str| roles.iter().position(|x| *x == r);
        vec![g("inp")?, g("inn").or_else(|| g("out"))?, g("out")?, g("vp")?, g("vn")?]
    };
    let vs = (vp - vn) / 2.0;
    let mut benches = opamp_benches_cm(&["inp", "inn", "out", "vp", "vn"], vp, vn, t_step, 0.5, rf, cm, 100);
    if f_max != 1e9 {
        benches[1].ana = Ana::Ac { f1: 0.1, f2: f_max, ppd: 20 };
    }
    if cfa.is_some() {
        benches[1] = resistor_in_loop(benches[1].clone());
    }
    benches[3] = with_edge(benches[3].clone(), edge);
    let rig = OpampRig { benches, m, vp, vn, cm, cfa };
    let t = fit_opamp_core(&rig)?;
    let mut at = BTreeMap::new();
    at.insert("vs".into(), vs);
    let mut f = finish_fit("opamp", Some("5pin".into()), t.q, pinmap, at, m, &t.o, &OPAMP_FLOORS);
    f.err.extend(rig.figures(&t.o));
    f.max_err = f.err.values().cloned().fold(0.0, f64::max);
    // the rest in their own unit (pm_deg, vos_v, swing_v, cmrr_db, psrr_db) or relative without a limit
    let both = |k: &str| Some((*t.o.get(k)?, *m.get(k)?));
    for (key, name) in [("pm", "pm_deg"), ("vos", "vos_v"), ("cmrr_db", "cmrr_db"), ("psrr_db", "psrr_db")] {
        if let Some((a, b)) = both(key) {
            f.err.insert(name.into(), if key == "pm" { wrapped_pm(a - b).abs() } else { (a - b).abs() });
        }
    }
    if let (Some((omx, vmx)), Some((omn, vmn))) = (both("vout_max"), both("vout_min")) {
        f.err.insert("swing_v".into(), (omx - vmx).abs().max((omn - vmn).abs()));
    }
    for (key, floor) in [("ib", 1e-12), ("isc", 1e-9), ("zout", 1.0)] {
        if let Some((a, b)) = both(key) {
            f.err.insert(key.into(), rel_err(a, b, floor));
        }
    }
    f.norm = t.norm;
    opamp_debug(&format!("fit_opamp result {:?} norm {:?}", f.params, f.norm));
    Some(f)
}

fn fit_opamp_core(rig: &OpampRig) -> Option<Try> {
    let m = rig.m;
    let get = |k: &str| m.get(k).copied().filter(|x| x.is_finite());
    let vs = (rig.vp - rig.vn) / 2.0;
    let gbw = get("gbw")?;
    let target = LoopTarget { fc: gbw, lf: get("gbw_lf").filter(|x| *x > 0.0).unwrap_or(gbw), pm: get("pm").map(wrapped_pm), lead: rig.cfa.is_some() };
    let mut q = Values::new();
    q.insert("gain".into(), 10f64.powf(get("a0_db")? / 20.0));
    q.insert("slew".into(), get("slew").filter(|s| *s > 0.0).unwrap_or((gbw * 0.5).max(1.0)));
    q.insert("vos".into(), get("vos").unwrap_or(0.0));
    q.insert("iq".into(), get("iq").unwrap_or(1e-3).abs().max(1e-9));
    q.insert("rout".into(), get("zout").unwrap_or(50.0).clamp(0.01, rout_limit(m)));
    // vout_max / vout_min are measured from mid-supply
    let r = get("headroom").unwrap_or(0.0).max(0.0);
    q.insert("rail_hi".into(), get("vout_max").map(|x| (vs - x).max(0.0)).unwrap_or(r));
    q.insert("rail_lo".into(), get("vout_min").map(|x| (vs + x).max(0.0)).unwrap_or(r));
    if let Some(x) = get("ib") {
        q.insert("ib".into(), x.abs());
    }
    if let Some(x) = get("cmrr_db") {
        q.insert("cmrr_db".into(), x);
    }
    if let Some(x) = get("psrr_db") {
        q.insert("psrr_db".into(), -20.0 * (ratio(x) + half_cm(&q)).log10());
        q.insert("vs_nom".into(), rig.vp - rig.vn);
    }
    if let Some(x) = get("isc").filter(|x| *x > 0.0) {
        q.insert("isc".into(), x.max(1e-6));
    }
    let run = |q: Values| rig.run(q);
    // from one start: with the loop solved for all three figures, corrected until nothing gets better
    let full = |q: &Values, target: Option<LoopTarget>| -> Option<Try> {
        let mut q = q.clone();
        if let Some(t) = &target {
            set_loop(&mut q, t);
        }
        let first = run(q.clone()).or_else(|| {
            // an output that reaches the rails exactly with a tiny output resistance can leave the open-loop operating
            // point without a solution: a 50 mV margin and 1 Ohm
            for (k, least) in [("rail_hi", 0.05), ("rail_lo", 0.05), ("rout", 1.0)] {
                let v = q.get(k).copied().unwrap_or(0.0).max(least);
                q.insert(k.into(), v);
            }
            run(q)
        })?;
        Some(refine(first, target, &run, &|t, s, step| correct_opamp(t, m, s.as_ref(), step)))
    };
    let mut cands: Vec<Try> = full(&q, Some(target)).into_iter().collect();
    // an output resistance far above the load's drags the swing: a low one instead where that is over its limit
    if cands.first().is_none_or(|t| norm_worst(&t.norm) > 1.0) && q["rout"] > 200.0 {
        let mut q = q.clone();
        q.insert("rout".into(), 200.0);
        cands.extend(full(&q, Some(target)));
    }
    let Some(base) = plain_opamp(rig) else { return cands.into_iter().min_by(|a, b| a.score.total_cmp(&b.score)) };
    let base_err = rig.figures(&base.o);
    // a single-pole fit over its limits is no live part: nothing of it has to be kept
    let live = norm_worst(&base.norm) <= 1.0;
    let fine = |t: &Try| !live && norm_worst(&t.norm) < norm_worst(&base.norm) || !worse(&rig.figures(&t.o), &base_err);
    if !cands.iter().any(fine) {
        // the single-pole fit's own loop with the other figures corrected around it
        let mut q2 = base.q.clone();
        for k in ["rail_hi", "rail_lo", "ib", "cmrr_db", "psrr_db", "vs_nom", "isc"] {
            if let Some(v) = q.get(k) {
                q2.insert(k.into(), *v);
            }
        }
        cands.extend(full(&q2, None));
    }
    opamp_debug(&format!("fit_opamp: plain {:?} {:?}; full {:?}", base.q, base_err, cands.iter().map(|t| (&t.q, rig.figures(&t.o))).collect::<Vec<_>>()));
    let best = cands.into_iter().filter(fine).min_by(|a, b| a.score.total_cmp(&b.score)).filter(|t| t.score <= base.score).unwrap_or(base);
    if norm_worst(&best.norm) <= 1.0 {
        return Some(best);
    }
    let from = best.clone();
    // the crossing and the product move by 1.2 % at most where that is enough (AD8055)
    Some([0.12, 0.95].into_iter().find_map(|far| shared_error(&best, target, &run, far).filter(|t| norm_worst(&t.norm) <= 1.0)).unwrap_or(from))
}

/// One figure over its limit while the loop is exact (THS6222: the step is 22 % slower than the vendor's at the same loop,
/// limit 15 %): the crossing, the product and the phase margin move inside their own limits until the largest ratio is the
/// smallest. `far`: how far the crossing and the product may move, in parts of their limits. Every ratio in the result is
/// measured against the vendor's own figure.
fn shared_error(best: &Try, t0: LoopTarget, run: &dyn Fn(Values) -> Option<Try>, far: f64) -> Option<Try> {
    if best.norm.iter().any(|(k, v)| *v > if k == "slew" { 2.5 } else { 1.6 }) {
        return None;
    }
    let at = |x: [f64; 3]| {
        let t = LoopTarget { fc: t0.fc * (1.0 + 0.1 * x[0]), lf: t0.lf * (1.0 + 0.1 * x[1]), pm: t0.pm.map(|p| p + 10.0 * x[2]), ..t0 };
        let mut q = best.q.clone();
        set_loop(&mut q, &t);
        run(q)
    };
    let (mut x, mut now) = ([0.0f64; 3], at([0.0; 3])?);
    let mut step = 0.4;
    while step > 0.05 {
        let mut moved = false;
        for i in 0..3 {
            for d in [step, -step] {
                let mut y = x;
                let top = if i < 2 { far } else { 0.95 };
                y[i] = (y[i] + d).clamp(-top, top);
                if let Some(t) = at(y).filter(|t| norm_worst(&t.norm) < norm_worst(&now.norm) - 1e-3) {
                    (x, now, moved) = (y, t, true);
                }
            }
        }
        if !moved {
            step *= 0.5;
        }
    }
    Some(now)
}

fn norm_worst(n: &Values) -> f64 {
    n.values().cloned().fold(0.0, f64::max)
}

/// `fit_opamp_at` on a symmetric supply ±`vs` with the follower input at mid-supply and voltage feedback (the older
/// call shape; the PSpice-validated fits and the tests use it).
pub fn fit_opamp(m: &Values, roles: &[&str], vs: f64, t_step: f64) -> Option<Fit> {
    fit_opamp_at(m, roles, vs, -vs, 0.0, t_step, 0.0)
}

// ------------------------------------------------------------------------------------------------ comparator

const COMPARATOR_FLOORS: [(&str, f64); 4] = [("vth", 0.01), ("tpd", 1e-9), ("voh", 5.0), ("vol", 5.0)];

fn comparator_figures(o: &Values, m: &Values) -> Values {
    COMPARATOR_FLOORS.iter().filter_map(|(k, floor)| Some((k.to_string(), rel_err(*o.get(*k)?, *m.get(*k)?, *floor)))).collect()
}

/// Fit a comparator to the vendor measurements `m` (`comparator_measures_for`: vth, voh, vol, iq, tpd, od) on the
/// supply `vp`/`vn` the vendor was benched on: the threshold (`vos`), the supply current (`iq`), the delay (`tpd`), the
/// levels of a push-pull output (`voh_drop`, `vol`) or the sink resistance of an open-drain one (`opendrain`, `rout`).
/// `norm` holds the errors (delay 25 %, output levels 5 % of the supply span, threshold 100 mV).
pub fn fit_comparator_at(m: &Values, roles: &[&str], vp: f64, vn: f64) -> Option<Fit> {
    opamp_debug(&format!("fit_comparator_at {vp}/{vn} roles {roles:?} m {m:?}"));
    // a delay the step bench did not give leaves the default, it never removes the fit
    let tpd = m.get("tpd").copied().filter(|t| t.is_finite() && *t > 0.0).unwrap_or(1e-7);
    let vn_role = if roles.contains(&"vn") { "vn" } else { "gnd" };
    let pinmap = pinmap_for(roles, &["inp", "inn", "out", "vp", vn_role])?;
    let span = (vp - vn).abs().max(0.1);
    let od = m.get("od").copied().unwrap_or(0.0) > 0.5;
    // the threshold sweep and the step; the third bench only tells an open-drain output from a push-pull one
    let benches = comparator_benches_at(&["inp", "inn", "out", "vp", "vn"], vp, vn);
    let run = |q: Values| -> Option<Try> {
        let o = engine_measures(&benches[..2], "comparator", None, &q, &[0, 1, 2, 3, 4], &|p| comparator_measures(p)).ok()?;
        let norm = comparator_norm(&o, m, vp, vn);
        let iq = o.get("iq").zip(m.get("iq")).map(|(a, b)| rel_err(*a, *b, 1e-9) / OPAMP_LIMIT_IQ);
        let score = score(&norm, iq.as_slice());
        Some(Try { q, o, norm, score })
    };
    // the plain fit: the delay alone
    let mut plain = Values::new();
    plain.insert("tpd".into(), tpd.max(1e-10));
    plain.insert("opendrain".into(), 0.0);
    let base = run(plain.clone()).map(|t| {
        let mut q = t.q.clone();
        let (Some(a), Some(b)) = (t.o.get("tpd"), m.get("tpd")) else { return t };
        if *a > 0.0 && *b > 0.0 {
            q.insert("tpd".into(), (q["tpd"] * b / a).max(1e-10));
        }
        let off = |t: &Try| t.o.get("tpd").map(|x| rel_err(*x, *b, 1e-9)).unwrap_or(f64::MAX);
        run(q).filter(|n| off(n) < off(&t)).unwrap_or(t)
    });
    let mut q = plain;
    q.insert("opendrain".into(), if od { 1.0 } else { 0.0 });
    if let Some(th) = m.get("vth") {
        q.insert("vos".into(), comparator_vref(vp, vn) - th);
    }
    if let Some(iq) = m.get("iq").filter(|x| x.is_finite() && **x >= 0.0) {
        q.insert("iq".into(), iq.max(1e-12));
    }
    let low = m.get("vol").map(|v| v - vn);
    if od {
        // the sink against the bench's 10 kOhm pull-up
        let vl = low.unwrap_or(0.0).clamp(0.0, 0.99 * span);
        q.insert("rout".into(), (10e3 * vl / (span - vl)).clamp(1e-3, 1e6));
    } else {
        q.insert("vol".into(), low.unwrap_or(0.0));
        q.insert("voh_drop".into(), m.get("voh").map(|v| (vp - v).max(0.0)).unwrap_or(0.0));
    }
    let correct = |t: &Try, _: &(), step: f64| {
        let mut q = t.q.clone();
        let both = |k: &str| Some((*t.o.get(k)?, *m.get(k)?));
        for (key, param, zero) in [("tpd", "tpd", 0.0), ("iq", "iq", 0.0), ("vol", "rout", vn)] {
            if let (Some((a, b)), Some(v)) = (both(key), t.q.get(param)) {
                let (a, b) = (a - zero, b - zero);
                if a > 1e-15 && b > 1e-15 {
                    q.insert(param.into(), (v * (b / a).powf(step)).max(1e-12));
                }
            }
        }
        for (key, param, sign) in [("vth", "vos", -1.0), ("vol", "vol", 1.0), ("voh", "voh_drop", -1.0)] {
            if let (Some((a, b)), Some(v)) = (both(key), t.q.get(param)) {
                let v = v + step * sign * (b - a);
                q.insert(param.into(), if param == "voh_drop" { v.max(0.0) } else { v });
            }
        }
        (q, ())
    };
    let full = run(q).map(|t| refine(t, (), &run, &correct));
    let t = match (full, base) {
        (Some(f), Some(b)) if worse(&comparator_figures(&f.o, m), &comparator_figures(&b.o, m)) => b,
        (Some(f), _) => f,
        (None, b) => b?,
    };
    let mut f = finish_fit("comparator", None, t.q, pinmap, BTreeMap::new(), m, &t.o, &COMPARATOR_FLOORS);
    // the largest relative error of the figures with a limit; the output levels are fractions of a 5 V swing
    f.max_err = f.err.values().cloned().fold(0.0, f64::max);
    if let (Some(a), Some(b)) = (t.o.get("iq"), m.get("iq")) {
        f.err.insert("iq".into(), rel_err(*a, *b, 1e-9));
    }
    if let (Some(a), Some(b)) = (t.o.get("vth"), m.get("vth")) {
        f.err.insert("vth_v".into(), (a - b).abs());
    }
    f.norm = t.norm;
    Some(f)
}

/// `fit_comparator_at` on the 5 V bench (the older call shape; the PSpice-validated fits and the tests use it).
pub fn fit_comparator(m: &Values, roles: &[&str]) -> Option<Fit> {
    fit_comparator_at(m, roles, 5.0, 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROLES: [&str; 5] = ["inp", "inn", "out", "vp", "vn"];

    fn vendor(over: &[(&str, f64)]) -> Values {
        let mut m: Values = [
            ("gbw", 1e6), ("gbw_lf", 1e6), ("pm", 60.0), ("a0_db", 100.0), ("slew", 5e5), ("vos", 2e-4), ("iq", 1e-3), ("ib", 2e-8), ("zout", 60.0),
            ("vout_max", 4.0), ("vout_min", -3.6), ("headroom", 1.2), ("cmrr_db", 90.0), ("psrr_db", 85.0), ("isc", 0.02),
        ]
        .iter()
        .map(|(k, v)| (k.to_string(), *v))
        .collect();
        m.extend(over.iter().map(|(k, v)| (k.to_string(), *v)));
        m
    }

    /// The crossing, the gain-bandwidth product and the phase margin are three figures: a part whose product is twice
    /// its crossing is fitted on all of them. (A fit of the crossing and the margin alone left the product 40 % low.)
    #[test]
    fn crossing_product_and_margin_are_all_met() {
        for (fc, lf, pm) in [(1e6, 2e6, 60.0), (1e6, 1.02e6, 48.0), (3e6, 3.3e6, 20.0), (5e7, 6e7, -15.0), (1e6, 1.6e6, 75.0)] {
            let m = vendor(&[("gbw", fc), ("gbw_lf", lf), ("pm", pm), ("slew", 0.5 * fc)]);
            let f = fit_opamp(&m, &ROLES, 5.0, (20.0 / fc).max(8.0 / fc)).expect("a fit");
            assert!(f.err["gbw"] < 0.02 && f.err["gbw_lf"] < 0.02 && f.err["pm_deg"] < 1.0, "{fc} {lf} {pm}: {:?} {:?}", f.params, f.err);
            for k in ["a0_db", "iq", "vos", "headroom"] {
                assert!(f.err[k] < 0.02, "{k} {fc} {lf} {pm}: {:?} {:?}", f.params, f.err);
            }
        }
    }

    /// OP282G: the gain rises towards the crossing (3.58 MHz of product, 4.31 MHz of crossing) while the phase lags. A
    /// single pole left the product 20 % high and the margin 33 degrees high.
    #[test]
    fn a_crossing_above_the_product_with_lag_is_met() {
        let m = vendor(&[("gbw", 4.306e6), ("gbw_lf", 3.585e6), ("pm", 56.66), ("slew", 6.9e6), ("a0_db", 85.7), ("zout", 350.0), ("vout_max", 4.31), ("vout_min", -4.22), ("headroom", 0.735)]);
        let f = fit_opamp(&m, &ROLES, 5.0, 2e-5).expect("a fit");
        assert!(f.err["gbw"] < 0.02 && f.err["gbw_lf"] < 0.04 && f.err["pm_deg"] < 2.0, "{:?} {:?}", f.params, f.err);
    }

    /// THS6222 with 1 kOhm: 1.29 GV/s where the engine's loop with the same crossing, product and margin gives 1.0 GV/s.
    /// The step was 22 % off its 15 % with the loop exact.
    #[test]
    fn a_step_faster_than_the_loop_gives_shares_its_error() {
        let m = vendor(&[("gbw", 1.437e8), ("gbw_lf", 2.133e8), ("pm", 56.88), ("slew", 1.289e9), ("a0_db", 59.55), ("zout", 2.0), ("vout_max", 2.0059), ("vout_min", -1.9899), ("headroom", 3.002), ("isc", 0.504), ("iq", 0.0229), ("psrr_db", 66.9)]);
        let f = fit_opamp_at(&m, &ROLES, 5.0, -5.0, 0.0, 2e-6, 1e3).expect("a fit");
        assert!(f.norm.values().all(|x| *x <= 1.0) && f.err["slew"] > 0.05, "{:?} {:?}", f.params, f.norm);
        // the figures an earlier fit had right stay within 2 points
        assert!(f.err["gbw"] < 0.02 && f.err["gbw_lf"] < 0.02, "{:?}", f.err);
    }

    /// LMH6703, AD8010 and AD8003 with 1 kOhm: the loop gain falls by less than ten from a tenth of the crossing on, with
    /// less lag than one zero in the right half plane gives. The product was 36, 43 and 16 % off.
    #[test]
    fn a_current_feedback_loop_keeps_its_product() {
        for (fc, lf, pm, a0, rinn) in [(1.297e9, 0.655e9, 41.5, 45.5, 20.9), (335e6, 151.7e6, 38.3, 53.1, 12.0), (1.197e9, 526e6, 64.8, 44.45, 25.0), (176e6, 126e6, 81.0, 50.0, 60.0)] {
            let m = vendor(&[("gbw", fc), ("gbw_lf", lf), ("pm", pm), ("a0_db", a0), ("slew", 0.5 * fc), ("iq", 0.0109)]);
            let m: Values = m.into_iter().filter(|(k, _)| !["zout", "cmrr_db"].contains(&k.as_str())).collect();
            let f = fit_opamp_as(&m, &ROLES, (5.0, -5.0, 0.0), (2e-6, STEP_EDGE), 1e3, 1e11, Some(Cfa { rinn, rf: 1e3 })).expect("a fit");
            assert!(["gbw", "gbw_lf", "pm_deg"].iter().all(|k| f.norm[*k] < 0.3), "{fc}: {:?} {:?}", f.params, f.norm);
        }
    }

    /// THS3491: 4 V/ns behind an input edge of 2 V/ns read as the edge.
    #[test]
    fn a_slew_above_the_input_edge_is_read_with_a_faster_edge() {
        let slew = |edge: f64| {
            let b = with_edge(opamp_benches_cm(&ROLES, 5.0, -5.0, 2e-6, 0.5, 0.0, 0.0, 100).remove(3), edge);
            let q: Values = [("gain", 1e4), ("gbw", 5e9), ("slew", 4e9), ("vos", 0.0), ("iq", 0.01), ("rout", 5.0)].iter().map(|(k, v)| (k.to_string(), *v)).collect();
            let p = engine_bench(&b, "opamp", Some("5pin"), &q, &[0, 1, 2, 3, 4]).unwrap().unwrap();
            opamp_measures_full(&[Plot::default(), Plot::default(), Plot::default(), p], 5.0, -5.0, 0.0)["slew"]
        };
        let own = slew(STEP_EDGE);
        assert!(own < 2.2e9 && edge_for(own, 5.0) < STEP_EDGE, "{own:e}");
        let s = slew(edge_for(own, 5.0));
        assert!((s / 4e9 - 1.0).abs() < 0.1, "{s:e}");
        assert_eq!(edge_for(5e8, 5.0), STEP_EDGE);
    }

    /// The loop of a current-feedback amplifier depends on the feedback resistor alone: half of it, twice the product.
    #[test]
    fn a_current_feedback_record_answers_to_its_feedback_resistor() {
        let q: Values = [("gain", 200.0), ("gbw", 5e8), ("slew", 2e9), ("vos", 0.0), ("iq", 0.01), ("rout", 5.0), ("fz1", 3e9), ("fp3", 9e9)].iter().map(|(k, v)| (k.to_string(), *v)).collect();
        let eq = Cfa { rinn: 20.0, rf: 1e3 }.record(&q, &[0, 1, 2, 3, 4], 5).unwrap();
        let product = |r: f64| {
            let mut b = resistor_in_loop(opamp_benches_cm(&ROLES, 5.0, -5.0, 1e-6, 0.5, 0.0, 0.0, 100).remove(1));
            for e in &mut b.els {
                if let El::R { name, r: x, .. } = e {
                    if name == "RFB" {
                        *x = r;
                    }
                }
            }
            let p = engine_record_bench(&b, &eq).unwrap().unwrap();
            let v = p.cget("v(bsout)").unwrap();
            let i = p.x.iter().position(|f| *f >= 2e7).unwrap();
            v[i].0.hypot(v[i].1) * p.x[i]
        };
        let (a, b) = (product(1e3), product(490.0));
        assert!((a / 5e8 - 1.0).abs() < 0.05 && (b / a - 2.0).abs() < 0.05, "{a:e} {b:e}");
    }

    /// LM4766: the supply rejection (92.8 dB) is far better than the common-mode term alone would leave it (82 dB). It
    /// stayed 7.7 dB off.
    #[test]
    fn supply_rejection_is_met_beside_a_poor_common_mode_rejection() {
        for (cm, ps) in [(76.05, 92.79), (60.0, 110.0), (90.0, 60.0)] {
            let f = fit_opamp(&vendor(&[("cmrr_db", cm), ("psrr_db", ps)]), &ROLES, 5.0, 2e-5).expect("a fit");
            assert!(f.err["psrr_db"] < 1.0 && f.err["cmrr_db"] < 1.0, "{cm} {ps}: {:?} {:?}", f.params, f.err);
        }
    }

    #[test]
    fn the_gain_bandwidth_product_is_judged() {
        let v = vendor(&[]);
        let mut o = v.clone();
        o.insert("gbw_lf".into(), 0.8e6);
        let n = opamp_norm(&o, &v, 5.0, -5.0);
        assert!((n["gbw_lf"] - 2.0).abs() < 1e-9, "20 % off a 10 % limit: {n:?}");
        assert_eq!(n["gbw"], 0.0);
    }

    /// A fit never makes a figure of the plain fit more than 2 points worse.
    #[test]
    fn a_figure_that_gets_worse_is_seen() {
        let e = |x: &[(&str, f64)]| -> Values { x.iter().map(|(k, v)| (k.to_string(), *v)).collect() };
        let base = e(&[("gbw", 0.01), ("gbw_lf", 0.02), ("slew", 0.30)]);
        assert!(!worse(&e(&[("gbw", 0.029), ("gbw_lf", 0.0), ("slew", 0.1)]), &base));
        assert!(worse(&e(&[("gbw", 0.0), ("gbw_lf", 0.05), ("slew", 0.0)]), &base));
        assert!(worse(&e(&[("gbw", f64::NAN)]), &base));
        assert!(!worse(&e(&[("iq", 9.0)]), &base), "a figure only one side has is not compared");
    }

    /// A TTL-level output (high 2.6 V on 5 V) is fitted with its levels and its delay. (The delay kept half its value
    /// when a correction counted only if the worst figure, the output high, got better.)
    #[test]
    fn a_ttl_level_comparator_keeps_its_delay_and_its_levels() {
        let m: Values = [("vth", 2.501), ("voh", 2.6), ("vol", 0.35), ("iq", 4e-3), ("tpd", 14e-9), ("od", 0.0)].iter().map(|(k, v)| (k.to_string(), *v)).collect();
        let f = fit_comparator(&m, &ROLES).expect("a fit");
        assert!(f.err["tpd"] < 0.02 && f.err["voh"] < 0.01 && f.err["vol"] < 0.01 && f.err["iq"] < 0.02, "{:?} {:?}", f.params, f.err);
        assert!(f.norm.values().all(|x| *x < 0.2), "{:?}", f.norm);
        // an open-drain output keeps its sink resistance and no output levels
        let m: Values = [("vth", 2.5), ("voh", 5.0), ("vol", 0.2), ("iq", 4e-4), ("tpd", 1.3e-6), ("od", 1.0)].iter().map(|(k, v)| (k.to_string(), *v)).collect();
        let f = fit_comparator(&m, &ROLES).expect("a fit");
        assert_eq!(f.params["opendrain"], 1.0);
        assert!(!f.params.contains_key("vol") && f.err["tpd"] < 0.02 && f.err["vol"] < 0.01, "{:?} {:?}", f.params, f.err);
    }

    #[test]
    fn the_sentence_names_the_figure() {
        let map = |x: &[(&str, f64)]| -> Values { x.iter().map(|(k, v)| (k.to_string(), *v)).collect() };
        let f = Fit { ty: "opamp".into(), norm: map(&[("gbw", 0.05), ("gbw_lf", 0.33), ("vos_v", 0.1)]), err: map(&[("isc", 0.68), ("ib", 0.02)]), max_err: 0.033, ..Default::default() };
        assert_eq!(fit_sentence(&f), "Largest error: gain-bandwidth 3.3 %. Short-circuit current 68 % off.");
        let f = Fit { norm: map(&[("vos_v", 2.0), ("gbw", 4.32), ("a0_db", 0.5), ("swing", 1.5)]), err: map(&[("swing_v", 0.75)]), ..f };
        assert_eq!(fit_sentence(&f), "Largest error: unity-gain crossing 43.2 %.");
        assert_eq!(over_limit_detail(&f), "Over the limit: unity-gain crossing 43.2 % (4.3x the limit); offset 1.0 mV (2.0x the limit); output swing 750 mV (1.5x the limit).");
        let f = Fit { norm: map(&[("voh", 2.4), ("tpd", 1.6)]), err: Values::new(), ..f };
        assert_eq!(fit_sentence(&f), "Largest error: output high 12.0 % of the supply.");
        let f = Fit { norm: map(&[("tpd", 0.0001)]), ..f };
        assert_eq!(fit_sentence(&f), "All errors under 1 % of their limits.");
    }
}
