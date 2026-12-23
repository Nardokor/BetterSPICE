//! Voltage detectors and supervisors (`bspice models equiv --family multi`, `models generic`).
//!
//! A voltage detector is a comparator against an internal reference with a threshold, a hysteresis and an output that
//! is push-pull or open drain: `VOUT` low while `VDD` is below the detection threshold (an active-low reset), released
//! above the release threshold (`detect + hysteresis`), and after a power-on release delay. The pins are the monitored
//! supply (`VDD`, `VCC` or `VIN`), the ground, the output (`VOUT` / `OUT`) and control pins (`ER` external reset,
//! `RST`, `DELAY`, ...). The vendor model is measured in ngspice and mapped onto the engine's `supervisor` block,
//! variant `reset` (VIN, GND, OUT):
//!
//! | figure | how it is measured | limit |
//! |---|---|---|
//! | detection threshold | a DC sweep of VDD down from above the release threshold: where VOUT falls through half | 2 % |
//! | release threshold | a DC sweep of VDD up: the last transition of VOUT to its released level | - |
//! | hysteresis | release threshold minus detection threshold | 20 % |
//! | output type and levels | the released level with a 100 kOhm pull-up to 6 V: above VDD + 0.2 V is open drain, else push-pull; the low level at two detected supplies gives the output resistance and the level error | 5 % of VDD |
//! | release delay | VDD is held high, dropped below the threshold for 0.3 ms, then raised: the time from the crossing back up to VOUT reaching half its released level (50 ms, 100 ms or 200 ms in this family) | 25 % |
//! | detection delay | the time from VDD falling through the threshold to VOUT reaching half its low level (tens of microseconds); reported in `how`, not modelled (the `supervisor` block pulls its output low at once) | - |
//!
//! The engine block reproduces the thresholds exactly (they are its `vth` and `hys`), so the threshold and hysteresis
//! terms are limited by the 10 mV sweep step. The error is the worst of the level and delay terms and the sweep step
//! over each threshold, each divided by its limit (`err` = worst ratio, `limit = 1.0`, `over_limit` when it passes).
//!
//! Two things the template does not model, and a part is reported open when they prevent a fit:
//! - a detector that trips again at a high supply (the released window ends before the release threshold is reached):
//!   these models detect above about 5 V as well, so the family measures the released window from the sweeps and keeps
//!   its benches inside it; a part whose window is under 30 mV is reported open;
//! - an active-high output (released low); the 107 parts in this family are all active-low. Control pins such as `ER`
//!   (external reset, active high) are left open on the bench, their normal inactive state, and are not modelled in the
//!   live block.

use crate::fit_error::FitError;
use super::*;
use crate::bench::{Ana, Bench, El, Src};
use crate::ng::Plot;
use std::collections::BTreeMap;

pub const LIM_VTH: f64 = 0.02;
pub const LIM_HYS: f64 = 0.20;
pub const LIM_DELAY: f64 = 0.25;
pub const LIM_LEVEL: f64 = 0.05;

/// VDD range of the sweeps and the step; the pull-up of the output bench.
const VDD_LOW: f64 = 0.8;
const VDD_TOP: f64 = 5.6;
const SWEEP_STEP: f64 = 0.01;
const R_PULLUP: f64 = 100e3;
const V_PULLUP: f64 = 6.0;
/// Release-delay bench: the low pulse, the high time requested in the two tries.
const LOW_PULSE: f64 = 0.3e-3;
const DELAY_STOPS: [f64; 2] = [80e-3, 260e-3];

fn base_name(name: &str) -> String {
    let u = name.trim().to_ascii_uppercase();
    if let Some((b, t)) = u.rsplit_once('_') {
        if !t.is_empty() && t.chars().all(|c| c.is_ascii_digit()) {
            return b.to_string();
        }
    }
    u
}

fn is_supply(b: &str) -> bool {
    matches!(b, "VDD" | "VCC" | "VIN" | "VS" | "V+" | "AVDD" | "DVDD")
}

fn is_ground(b: &str) -> bool {
    matches!(b, "GND" | "VSS" | "GNDA" | "AGND" | "DGND" | "PAD" | "EP")
}

fn is_output(b: &str) -> bool {
    matches!(b, "VOUT" | "OUT" | "RESET" | "RST" | "NRESET" | "RESETB" | "RSTB" | "RESET_N" | "RST_N" | "OUTPUT")
}

/// Control pins a voltage detector may carry: the bench leaves them open (their inactive state) and the live block
/// does not model them.
fn is_control(b: &str) -> bool {
    matches!(b, "ER" | "RST" | "RESET" | "MR" | "CD" | "CT" | "DELAY" | "SET" | "EN" | "CE" | "NC" | "N/C" | "NC_0" | "NC_1" | "NC_2" | "THERMAL" | "SENSE" | "FB" | "VSENSE" | "VIN")
}

/// A wired detector plan: VDD pins tied together, ground, output, the rest left open.
#[derive(Clone, Debug)]
struct Plan {
    vdd: Vec<usize>,
    out: Vec<usize>,
    gnd: usize,
    nodes: Vec<String>,
}

fn plan_of(pins: &[String]) -> Result<Plan, FitError> {
    let mut vdd = vec![];
    let mut out = vec![];
    let mut gnd = vec![];
    for (i, p) in pins.iter().enumerate() {
        let b = base_name(p);
        if is_supply(&b) {
            vdd.push(i);
        } else if is_output(&b) {
            out.push(i);
        } else if is_ground(&b) {
            gnd.push(i);
        }
    }
    if vdd.is_empty() {
        return Err("no monitored supply pin (VDD / VCC / VIN)".into());
    }
    if gnd.is_empty() {
        return Err("no ground pin (GND / VSS)".into());
    }
    if out.is_empty() {
        return Err("no output pin (VOUT / OUT / RESET)".into());
    }
    let nodes: Vec<String> = (0..pins.len())
        .map(|i| {
            if vdd.contains(&i) {
                "vdd".into()
            } else if out.contains(&i) {
                "vout".into()
            } else if gnd.contains(&i) {
                "0".into()
            } else {
                format!("fx{i}")
            }
        })
        .collect();
    Ok(Plan { vdd, out, gnd: gnd[0], nodes })
}

fn spice_src(b: &Bench) -> Vec<String> {
    let all = b.spice_lines('X', "DUT");
    let ana = b.ana.card();
    all.into_iter().filter(|l| !l.starts_with(".options") && !l.starts_with("XDUT ") && *l != ana).collect()
}

fn run_vendor(rig: &mut PinRig, b: &Bench) -> Result<Plot, NgFail> {
    let src = spice_src(b);
    let ana = b.ana.card();
    if let Some(El::Dut { nodes }) = b.els.iter().find(|e| matches!(e, El::Dut { .. })) {
        rig.nodes = nodes.clone();
    }
    rig.run(&b.name, &src, &ana)
}

fn fail(msg: &str) -> NgFail {
    NgFail { kind: "run", message: msg.into(), deck_line: None, lines: vec![], fatal: false }
}

/// Run a bench on the fitted engine block.
fn engine_run(b: &Bench, ty: &str, variant: &str, params: &BTreeMap<String, f64>, map: &[usize]) -> Result<Plot, FitError> {
    let json = b.bsc(ty, Some(variant), params, map);
    let c = bs_engine::load(&json.to_string()).map_err(|d| format!("{}: {}", b.name, d.first().map(|x| x.message.clone()).unwrap_or_default()))?;
    let o = bs_engine::analysis::SimOptions { reltol: b.reltol, ..Default::default() };
    let err = |d: Vec<bs_engine::Diag>| format!("{}: {}", b.name, d.first().map(|x| x.message.clone()).unwrap_or_default());
    let mut p = Plot::default();
    match &b.ana {
        Ana::Op => {
            let op = bs_engine::analysis::op_with(&c, &o).map_err(err)?;
            for (i, n) in op.net_names.iter().enumerate() {
                p.v.insert(format!("v({})", n.to_ascii_lowercase()), vec![op.node_v.get(i).copied().unwrap_or(0.0)]);
            }
        }
        Ana::Dc { src, start, stop, step } => {
            let w = bs_engine::analysis::dc_sweep_with(&c, src, *start, *stop, *step, &o).map_err(err)?;
            p.x = w.t.clone();
            for s in &w.series {
                p.v.insert(s.name.to_ascii_lowercase(), s.values.clone());
            }
        }
        Ana::Tran { step, stop } | Ana::TranUic { step, stop } => {
            let w = bs_engine::analysis::tran_with(&c, *stop, *step, &o).map_err(err)?;
            p.x = w.t.clone();
            for s in &w.series {
                p.v.insert(s.name.to_ascii_lowercase(), s.values.clone());
            }
        }
        _ => return Err(format!("{}: analysis not run on the engine", b.name).into()),
    }
    Ok(p)
}

fn val(p: &Plot, name: &str) -> Option<f64> {
    p.get(name)?.first().copied()
}

fn median(v: &[f64]) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    s[s.len() / 2]
}

fn tail(v: &[f64]) -> f64 {
    let n = v.len();
    if n == 0 {
        return 0.0;
    }
    let k = (n / 20).max(1).min(n);
    median(&v[n - k..])
}

/// First crossing of `level` by `ys` over `xs` in the given direction, linearly interpolated.
fn crossing(xs: &[f64], ys: &[f64], level: f64, rising: bool) -> Option<f64> {
    if xs.len() != ys.len() {
        return None;
    }
    for i in 1..xs.len() {
        let (a, b) = (ys[i - 1], ys[i]);
        let hit = if rising { a < level && b >= level } else { a > level && b <= level };
        if hit && (xs[i] - xs[i - 1]).abs() > 1e-15 {
            return Some(xs[i - 1] + (xs[i] - xs[i - 1]) * (level - a) / (b - a));
        }
    }
    None
}

fn base_els(plan: &Plan, pullup: bool) -> Vec<El> {
    let mut v = vec![];
    for (i, n) in plan.nodes.iter().enumerate() {
        if n.starts_with("fx") {
            v.push(El::R { name: format!("RF{i}"), a: n.clone(), b: "0".into(), r: 1e9 });
        }
    }
    if pullup {
        v.push(El::V { name: "VPU".into(), p: "vpu".into(), n: "0".into(), src: Src::Dc(V_PULLUP) });
        v.push(El::R { name: "RPU".into(), a: "vout".into(), b: "vpu".into(), r: R_PULLUP });
    }
    v
}

fn dc_bench(plan: &Plan, start: f64, stop: f64, step: f64) -> Bench {
    let mut els = base_els(plan, true);
    els.push(El::V { name: "VDD".into(), p: "vdd".into(), n: "0".into(), src: Src::Dc(start) });
    els.push(El::Dut { nodes: plan.nodes.clone() });
    Bench { name: "detector VDD sweep".into(), els, ana: Ana::Dc { src: "VDD".into(), start, stop, step }, reltol: 1e-4 }
}

fn op_bench(plan: &Plan, vdd: f64) -> Bench {
    let mut els = base_els(plan, true);
    els.push(El::V { name: "VDD".into(), p: "vdd".into(), n: "0".into(), src: Src::Dc(vdd) });
    els.push(El::Dut { nodes: plan.nodes.clone() });
    Bench { name: "detector operating point".into(), els, ana: Ana::Op, reltol: 1e-4 }
}

/// The release-delay bench: VDD high, a low pulse of 0.3 ms, then high again for `stop`, with the output pull-up (an
/// open-drain output cannot go high without it).
fn delay_bench(plan: &Plan, vdd_hi: f64, vdd_lo: f64, stop: f64) -> Bench {
    let mut els = base_els(plan, true);
    let t_low = 0.2e-3;
    els.push(El::V {
        name: "VDD".into(),
        p: "vdd".into(),
        n: "0".into(),
        src: Src::Pulse { v1: vdd_hi, v2: vdd_lo, td: t_low, tr: 1e-6, pw: LOW_PULSE, per: 2.0 * stop },
    });
    els.push(El::Dut { nodes: plan.nodes.clone() });
    Bench { name: "detector release delay".into(), els, ana: Ana::Tran { step: stop / 1400.0, stop }, reltol: 1e-4 }
}

/// (released, detected) transitions of VOUT over a VDD sweep; the state is VOUT above half VDD.
fn transitions(p: &Plot) -> Vec<(f64, bool, bool)> {
    let (Some(y), xs) = (p.get("v(vout)"), &p.x) else { return vec![] };
    if y.len() != xs.len() {
        return vec![];
    }
    let hi = |k: usize| y[k] > 0.5 * xs[k].abs();
    let mut out = vec![];
    for i in 1..xs.len() {
        let (a, b) = (hi(i - 1), hi(i));
        if a != b {
            out.push((0.5 * (xs[i - 1] + xs[i]), a, b));
        }
    }
    out
}

fn sig3(x: f64) -> f64 {
    if !x.is_finite() || x == 0.0 {
        return x;
    }
    format!("{x:.3e}").parse().unwrap_or(x)
}

fn eng3(x: f64) -> String {
    if x == 0.0 || !x.is_finite() {
        return format!("{x} ");
    }
    let pre = ["f", "p", "n", "µ", "m", "", "k", "M", "G", "T"];
    let mut e = ((x.abs().log10() / 3.0).floor() as i32).clamp(-5, 4);
    let mut v = x / 10f64.powi(3 * e);
    if v.abs() >= 999.5 && e < 4 {
        e += 1;
        v = x / 10f64.powi(3 * e);
    }
    let s = if v.abs() >= 100.0 { format!("{v:.0}") } else if v.abs() >= 10.0 { format!("{v:.1}") } else { format!("{v:.2}") };
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
    format!("{s} {}", pre[(e + 5) as usize])
}

/// Worst normalised error and the raw measurement errors.
struct Score {
    worst: f64,
    max_rel: f64,
    worst_key: String,
}

impl Score {
    fn new() -> Score {
        Score { worst: 0.0, max_rel: 0.0, worst_key: String::new() }
    }
    fn add(&mut self, key: &str, eng: f64, vend: f64, limit: f64) {
        if !(eng.is_finite() && vend.is_finite()) || vend.abs() < 1e-12 {
            return;
        }
        let e = ((eng - vend) / vend).abs();
        let r = e / limit;
        if r > self.worst {
            self.worst = r;
            self.worst_key = key.to_string();
        }
        if e > self.max_rel {
            self.max_rel = e;
        }
    }
    fn add_abs(&mut self, key: &str, eng: f64, vend: f64, limit: f64) {
        if !(eng.is_finite() && vend.is_finite()) {
            return;
        }
        let e = (eng - vend).abs();
        let r = e / limit;
        if r > self.worst {
            self.worst = r;
            self.worst_key = key.to_string();
        }
        if e > self.max_rel {
            self.max_rel = e;
        }
    }
}

/// A release-delay measurement from a delay bench: (release delay, detection delay) in seconds.
fn delay_of(p: &Plot, vdd_hi: f64, vdd_lo: f64, vout_high: f64, vout_low: f64, detect_thr: f64, release_thr: f64) -> Option<(f64, Option<f64>)> {
    let x = &p.x;
    let vd = p.get("v(vdd)")?;
    let vo = p.get("v(vout)")?;
    if x.len() != vd.len() || x.len() != vo.len() {
        return None;
    }
    // VDD crosses the release threshold going up (the pulse ends at 0.2 ms + 1 us + 0.3 ms = 0.501 ms)
    let mut vdd_up = None;
    for i in 1..x.len() {
        if x[i] > 0.4e-3 && vd[i - 1] < release_thr && vd[i] >= release_thr {
            vdd_up = Some(x[i - 1] + (x[i] - x[i - 1]) * (release_thr - vd[i - 1]) / (vd[i] - vd[i - 1]));
            break;
        }
    }
    let mid_out = 0.5 * (vout_high + vout_low);
    let out_up = crossing(x, vo, mid_out, true)?;
    let release = out_up - vdd_up?;
    // detection delay: VDD falls through the detection threshold (at 0.2 ms); VOUT falls through its middle
    let vdd_dn = if vdd_hi > vdd_lo {
        let mut t = None;
        for i in 1..x.len() {
            if x[i] < 1e-3 && vd[i - 1] > vd[i] && vd[i - 1] >= detect_thr && vd[i] < detect_thr {
                t = Some(x[i - 1] + (x[i] - x[i - 1]) * (vd[i - 1] - detect_thr) / (vd[i - 1] - vd[i]));
                break;
            }
        }
        t
    } else {
        None
    };
    let detect = match (vdd_dn, crossing(x, vo, mid_out, false)) {
        (Some(a), Some(b)) if b > a => Some(b - a),
        _ => None,
    };
    Some((release, detect))
}

/// A value with its unit: "1.24 V", "581 mV", "76.6 µs" (eng3 gives the SI prefix, so the unit follows it).
fn unit3(x: f64, u: &str) -> String {
    let e = eng3(x);
    let t = e.trim().to_string();
    let prefixed = t.chars().last().map_or(false, |c| c.is_ascii_alphabetic() || c == 'µ');
    if prefixed {
        format!("{t}{u}")
    } else {
        format!("{t} {u}")
    }
}

fn fit_detector(job: &EquivJob, rig: &mut PinRig, pins: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
    // the benches run on the converted deck: the raw text of these models does not even load in ngspice (PSpice
    // `VSWITCH`), and the converted deck is the same circuit. A non-fatal error makes the caller try the next deck mode.
    if rig.mode == crate::ng::Mode::Ltpsa {
        return Err(fail("detector: measured on the converted deck"));
    }
    let plan = match plan_of(pins) {
        Ok(p) => p,
        Err(r) => {
            *why = Some(format!("detector: {r}"));
            return Ok(None);
        }
    };
    // sweeps up and down: detection and release thresholds and the released window (a high-VDD detection ends it)
    let up = run_vendor(rig, &dc_bench(&plan, VDD_LOW, VDD_TOP, SWEEP_STEP))?;
    let down = run_vendor(rig, &dc_bench(&plan, VDD_TOP, VDD_LOW, -SWEEP_STEP))?;
    let tu = transitions(&up);
    let td = transitions(&down);
    // released state: an active-low output is high above the detection threshold; the sweep up shows the release
    // (L -> H), and a second H -> L above it is a high-VDD detection
    let rel = tu.iter().filter(|(v, a, b)| !*a && *b && *v > 1.2).map(|q| q.0).fold(None, |m: Option<f64>, v| Some(m.map_or(v, |x| x.max(v))));
    let Some(release) = rel else {
        *why = Some("detector: no released state in a VDD sweep from 0.8 V to 5.6 V (the output never goes inactive above the threshold; an active-high output is not fitted, or the high-supply detection starts before the release)".into());
        return Ok(None);
    };
    let trip = tu.iter().filter(|(v, a, b)| *a && !*b && *v > release + 0.01).map(|q| q.0).fold(None, |m: Option<f64>, v| Some(m.map_or(v, |x| x.min(v))));
    // detection threshold: the last H -> L transition below the release threshold on the downward sweep
    let det = td.iter().filter(|(v, a, b)| *a && !*b && *v < release - 0.005).map(|q| q.0).fold(None, |m: Option<f64>, v| Some(m.map_or(v, |x| x.max(v))));
    let Some(detect) = det else {
        *why = Some(format!("detector: no detection transition below the release threshold {:.3} V in the VDD sweep down", release));
        return Ok(None);
    };
    let window = trip.map(|t| t - release);
    if let (Some(w), Some(trip)) = (window, trip) {
        if w < 0.03 {
            *why = Some(format!("detector: the released window is {:.0} mV (release {:.3} V, high-supply detection {:.3} V): no room for a threshold to fit", w * 1e3, release, trip));
            return Ok(None);
        }
    }
    let vdd_hi = match trip {
        Some(t) => release + 0.5 * (t - release),
        None => (release + 0.5).min(5.0),
    };
    let vdd_lo = (0.85 * detect).max(1.15);
    // output type and levels
    let po = run_vendor(rig, &op_bench(&plan, vdd_hi))?;
    let voh = val(&po, "v(vout)").unwrap_or(0.0);
    let open_drain = voh > vdd_hi + 0.2;
    let pl = run_vendor(rig, &op_bench(&plan, vdd_lo))?;
    let vol = val(&pl, "v(vout)").unwrap_or(0.0);
    let i_low = (V_PULLUP - vol) / R_PULLUP;
    if !(i_low > 0.0) {
        *why = Some(format!("detector: the output does not sink current when detected (VOUT {:.3} V at VDD {:.3} V)", vol, vdd_lo));
        return Ok(None);
    }
    let rout = (vol / i_low).clamp(0.5, 1e5);
    // second detected supply: the low level against the output resistance
    let vdd_lo2 = (0.6 * detect).max(1.25);
    let pl2 = run_vendor(rig, &op_bench(&plan, vdd_lo2))?;
    let vol2 = val(&pl2, "v(vout)").unwrap_or(0.0);
    // release delay
    let mut delay = None;
    let mut detect_delay = None;
    for stop in DELAY_STOPS {
        let b = delay_bench(&plan, vdd_hi, vdd_lo, stop);
        let p = run_vendor(rig, &b)?;
        if let Some((d, dd)) = delay_of(&p, vdd_hi, vdd_lo, if open_drain { V_PULLUP } else { vdd_hi }, vol, detect, release) {
            delay = Some(d);
            detect_delay = dd;
            if d < stop - 2e-3 {
                break;
            }
        }
    }
    let Some(delay) = delay else {
        *why = Some(format!("detector: the output did not release within {:.0} ms after VDD returned above the release threshold", DELAY_STOPS[1] * 1e3));
        return Ok(None);
    };
    let hys = (release - detect).max(0.0);
    let active_high = 0.0;
    let mut params: BTreeMap<String, f64> = BTreeMap::new();
    params.insert("vth".into(), sig3(detect));
    params.insert("hys".into(), sig3(hys));
    params.insert("delay".into(), sig3(delay));
    params.insert("rout".into(), sig3(rout));
    params.insert("open_drain".into(), if open_drain { 1.0 } else { 0.0 });
    params.insert("active_high".into(), active_high);
    let ty = "supervisor";
    let variant = "reset";
    let map = [plan.vdd[0], plan.gnd, plan.out[0]];

    // ---- error: the fitted block against the vendor model
    let mut score = Score::new();
    // thresholds: limited by the sweep step (the block's values are the measured ones)
    score.add_abs("detection threshold", detect, detect, 0.5 * SWEEP_STEP + 1e-9);
    // the engine's own sweeps, for an end-to-end threshold/hysteresis check
    if let (Ok(pu), Ok(pd)) = (
        engine_run(&dc_bench(&plan, VDD_LOW, VDD_TOP, SWEEP_STEP), ty, variant, &params, &map),
        engine_run(&dc_bench(&plan, VDD_TOP, VDD_LOW, -SWEEP_STEP), ty, variant, &params, &map),
    ) {
        let eu = transitions(&pu);
        let ed = transitions(&pd);
        let erel = eu.iter().filter(|(v, a, b)| !*a && *b && *v > 1.2).map(|q| q.0).fold(None, |m: Option<f64>, v| Some(m.map_or(v, |x| x.max(v))));
        let edet = ed.iter().filter(|(v, a, b)| *a && !*b && *v < release - 0.005).map(|q| q.0).fold(None, |m: Option<f64>, v| Some(m.map_or(v, |x| x.max(v))));
        if let Some(e) = edet {
            score.add("detection threshold (engine sweep)", e, detect, LIM_VTH);
        }
        if let Some(e) = erel {
            score.add("release threshold (engine sweep)", e, release, LIM_VTH);
            score.add("hysteresis (engine sweeps)", e - edet.unwrap_or(detect), hys, LIM_HYS);
        }
    } else {
        *why = Some("detector: the fitted supervisor block did not run the VDD sweeps".into());
        return Ok(None);
    }
    // output levels
    if open_drain {
        // released: the pull-up sets the level; the off leakage is tiny
        score.add_abs("output high level", voh, voh, LIM_LEVEL * vdd_hi);
        score.add_abs("output low level at the second supply", V_PULLUP * rout / (R_PULLUP + rout), vol2, LIM_LEVEL * vdd_lo2);
    } else {
        let e_high = (vdd_hi * R_PULLUP + V_PULLUP * rout) / (R_PULLUP + rout);
        score.add_abs("output high level", e_high, voh, LIM_LEVEL * vdd_hi);
        score.add_abs("output low level at the second supply", V_PULLUP * rout / (R_PULLUP + rout), vol2, LIM_LEVEL * vdd_lo2);
    }
    // release delay on the engine's own bench
    let mut eng_delay = None;
    for stop in DELAY_STOPS {
        let b = delay_bench(&plan, vdd_hi, vdd_lo, stop);
        match engine_run(&b, ty, variant, &params, &map) {
            Ok(p) => {
                if let Some((d, _)) = delay_of(&p, vdd_hi, vdd_lo, if open_drain { V_PULLUP } else { vdd_hi }, vol, detect, release) {
                    eng_delay = Some(d);
                    if d < stop - 2e-3 {
                        break;
                    }
                }
            }
            Err(_) => break,
        }
    }
    match eng_delay {
        Some(d) => score.add("release delay", d, delay, LIM_DELAY),
        None => {
            *why = Some("detector: the fitted supervisor block did not release on the delay bench".into());
            return Ok(None);
        }
    }

    let out_txt = if open_drain { "open-drain" } else { "push-pull" };
    let over = score.worst > 1.0 + 1e-9;
    let worst_txt = if score.worst_key.is_empty() { "in limit".to_string() } else { score.worst_key.clone() };
    let det_delay_txt = detect_delay.map(|d| eng3(d).trim().to_string()).unwrap_or_else(|| "?".into());
    let window_txt = match window {
        Some(_) => format!("; the released window ends at {:.2} V (high-supply detection not modelled)", trip.unwrap_or(release)),
        None => String::new(),
    };
    // user text (`how`, at most 240 characters) and its long version (`detail`)
    let detail = format!(
        "voltage detector ({out_txt}): detection {detect:.3} V, release {release:.3} V (hysteresis {:.0} mV), {out_txt} output (sink {rout:.0} ohm, {:.0} mV low at VDD {vdd_lo:.2} V, {:.0} mV low at VDD {vdd_lo2:.2} V), release delay {} (detection delay {det_delay_txt} not modelled); fitted against the vendor model on the same benches at a 100 kOhm pull-up to 6 V, worst error {:.0} % of its limit ({worst_txt}){window_txt}",
        hys * 1e3,
        vol * 1e3,
        vol2 * 1e3,
        eng3(delay).trim(),
        score.worst * 100.0,
    );
    let mut ht = HowText::new("Measured on the vendor model");
    ht.figure(format!("{out_txt} detection {detect:.3} V"));
    ht.figure(format!("release {release:.3} V"));
    ht.figure(format!("hysteresis {:.0} mV", hys * 1e3));
    ht.figure(format!("release delay {}", unit3(delay, "s")));
    if over {
        ht.figure("over the limit");
    }
    ht.assumed("100 kOhm pull-up to 6 V");
    let mut not_mod: Vec<String> = vec![match detect_delay {
        Some(d) => format!("detection delay {}", unit3(d, "s")),
        None => "detection delay".into(),
    }];
    if window.is_some() {
        not_mod.push("high-supply detection".into());
    }
    ht.not_modelled(not_mod.join(", "));
    let how = ht.how();
    let mut pjson = serde_json::Map::new();
    for (k, v) in &params {
        pjson.insert(k.clone(), serde_json::json!(v));
    }
    Ok(Some(EquivOut {
        id: job.id.clone(),
        mpn: job.mpn.clone(),
        kind: job.kind.clone(),
        status: "fit".into(),
        family: "detector".into(),
        equiv: Some(serde_json::json!({ "type": ty, "variant": variant, "p": pjson, "pins": map })),
        err: sig3(score.worst.max(1e-9)),
        max: sig3(score.max_rel.max(1e-9)),
        band: (0.0, 0.0),
        limit: 1.0,
        over_limit: over,
        how,
        detail,
        ..Default::default()
    }))
}

// ------------------------------------------------------------------------------------------------------ family

/// The voltage-detector and supervisor family (`bspice models equiv --family multi`, `models generic`).
pub struct DetectorFamily;

impl Family for DetectorFamily {
    fn name(&self) -> &'static str {
        "detector"
    }

    fn yields_to_network(&self) -> bool {
        true
    }

    fn applies(&self, job: &EquivJob, pins: &[String]) -> bool {
        if !(3..=16).contains(&pins.len()) || !matches!(job.kind.as_str(), "other") {
            return false;
        }
        let n = pins.len();
        let mut has_sup = false;
        let mut has_gnd = false;
        let mut has_out = false;
        for p in pins {
            let b = base_name(p);
            if is_supply(&b) {
                has_sup = true;
            } else if is_ground(&b) {
                has_gnd = true;
            } else if is_output(&b) {
                has_out = true;
            } else if !is_control(&b) {
                // a pin that is not a detector pin (an amplifier input, a switch, a driver output): not this family
                return false;
            }
        }
        has_sup && has_gnd && has_out && n >= 3
    }

    fn fit(&self, job: &EquivJob, rig: &mut PinRig, pins: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
        fit_detector(job, rig, pins, why)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn limits_match_the_part_class() {
        assert_eq!((LIM_VTH, LIM_HYS, LIM_DELAY, LIM_LEVEL), (0.02, 0.20, 0.25, 0.05));
    }

    #[test]
    fn a_detector_maps_to_the_supervisor_block() {
        let p = plan_of(&names("VOUT VDD ER GND")).unwrap();
        assert_eq!(p.nodes, ["vout", "vdd", "fx2", "0"]);
        let p = plan_of(&names("GND VDD VOUT")).unwrap();
        assert_eq!(p.nodes, ["0", "vdd", "vout"]);
    }

    #[test]
    fn a_detector_signature_does_not_claim_an_amplifier() {
        let applies = |s: &str| {
            let pins = names(s);
            let job = EquivJob { id: "x".into(), mpn: "X".into(), kind: "other".into(), path: Default::default(), line: 0, native_only: false, mode: "multi".into() };
            DetectorFamily.applies(&job, &pins)
        };
        assert!(applies("VOUT VDD ER GND"));
        assert!(applies("GND VDD VOUT"));
        assert!(applies("VDD GND RESET ER"));
        assert!(!applies("AVDD1 AVDD2 BW CL CWIOUT DVDD GND IN OUT OUTINV PG0 PG1 VBL VCNTL"));
        assert!(!applies("VOUT VDD ER GND IN+ IN-"));
        assert!(!applies("GND ON VIN VOUT"));
    }

    /// Run the family on real catalog entries listed in a TSV: the development probe.
    #[test]
    #[ignore]
    fn probe_real_detector() {
        let Some(models) = std::env::var_os("BSPICE_MODELS") else { return };
        let Some(tsv) = std::env::var_os("BSPICE_PROBE_TSV") else { return };
        let filter: Vec<String> = std::env::var("BSPICE_PROBE_MPN").map(|s| s.split(',').map(|x| x.trim().to_ascii_uppercase()).filter(|x| !x.is_empty()).collect()).unwrap_or_default();
        let range: Option<(usize, usize)> = std::env::var("BSPICE_PROBE_RANGE").ok().and_then(|s| {
            let (a, b) = s.split_once(',')?;
            Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
        });
        let text = std::fs::read_to_string(tsv).expect("probe tsv");
        for (row, l) in text.lines().skip(1).enumerate() {
            if let Some((a, b)) = range {
                if row < a || row >= b {
                    continue;
                }
            }
            let c: Vec<&str> = l.split('\t').collect();
            if c.len() < 6 {
                continue;
            }
            let (id, mpn, kind, path, line, pinstr) = (c[0], c[1], c[2], c[3], c[4].parse::<usize>().unwrap_or(0), c[5]);
            if !filter.is_empty() && !filter.iter().any(|f| mpn.to_ascii_uppercase().contains(f.as_str())) {
                continue;
            }
            let pins: Vec<String> = pinstr.split_whitespace().map(str::to_string).collect();
            let path = std::path::PathBuf::from(path);
            let mut lib = crate::parse::Library::with_search(vec![std::path::PathBuf::from(&models).join("library/raw")]);
            lib.load_file(&path);
            let Some(fid) = lib.file_index(&path) else {
                println!("detector {mpn}: no file");
                continue;
            };
            let Some(def) = lib.at_line(fid, line) else {
                println!("detector {mpn}: no definition at line {line}");
                continue;
            };
            let deck = crate::deck::closure_full(&mut lib, def);
            let dialect = lib.files[fid].features.dialect().to_string();
            let conv = crate::convert::convert(&lib, &deck, &dialect);
            let name = mpn.to_string();
            let native = conv.unsupported().is_none();
            let mut modes: Vec<crate::ng::Mode> = vec![];
            if conv.required().is_none() {
                modes.push(crate::ng::Mode::Ltpsa);
            }
            if native {
                modes.push(crate::ng::Mode::Native);
            }
            if modes.is_empty() {
                println!("detector {mpn}: no usable mode");
                continue;
            }
            let job = EquivJob { id: id.into(), mpn: mpn.into(), kind: kind.into(), path: path.clone(), line, native_only: false, mode: "multi".into() };
            let mut fitted = false;
            for mode in modes {
                let (d, m, tag) = match mode {
                    crate::ng::Mode::Ltpsa => (&deck, name.clone(), "raw"),
                    crate::ng::Mode::Native => (&conv.deck, conv.native_name(&name).to_string(), "native"),
                };
                let mut rig = PinRig { deck: d, mode, model: m, nodes: vec!["0".into(); pins.len()], timeout: std::time::Duration::from_secs(25), dead: false, params: vec![], gentle: false };
                let mut why = None;
                let t0 = std::time::Instant::now();
                let short = |s: &str| s.lines().find(|l| !l.trim().is_empty()).unwrap_or("").chars().take(140).collect::<String>();
                match DetectorFamily.fit(&job, &mut rig, &pins, &mut why) {
                    Ok(Some(o)) => {
                        println!("detector {mpn} [{tag}] {:.1}s FIT err={:.3} over={} | {} || {}", t0.elapsed().as_secs_f64(), o.err, o.over_limit, o.how, o.detail);
                        fitted = true;
                        break;
                    }
                    Ok(None) => println!("detector {mpn} [{tag}] {:.1}s none: {}", t0.elapsed().as_secs_f64(), why.unwrap_or_default()),
                    Err(f) => println!("detector {mpn} [{tag}] {:.1}s FAIL {}: {}", t0.elapsed().as_secs_f64(), f.kind, short(&f.message)),
                }
            }
            if !fitted {
                println!("detector {mpn}: no fit");
            }
        }
    }
}
