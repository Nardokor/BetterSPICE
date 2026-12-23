//! `bspice models caps`: the capacitances of the MOSFETs that run live on a fitted `model-params` record.
//!
//! Vendor side (ngspice): Ciss, Coss and Crss over the drain voltage up to half the breakdown voltage (400 V at most), the
//! gate resistance the gate shows at 1 MHz, and the charge a slow gate ramp needs with a resistive load. The record's
//! threshold, KP and lambda are never changed: the level 1 part gets `cgs`, the VDMOS gate-drain curve (`cgdmin`,
//! `cgdmax`, `a`), the drain junction (`cbd`, `pb`, `mj`) and `rg` beside them, and the finished part is measured in the
//! engine on the same benches. [`verdict`] decides whether it gets them.

use crate::fit_error::FitError;
use super::*;
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

/// Frequency of the capacitance benches: low enough that the gate resistance does not divide the current.
const F_CAP: f64 = 1e5;
/// Frequency at which the gate resistance is read.
const F_RG: f64 = 1e6;
/// The lowest drain voltage. Not 0 V: a model that builds Cgd from two switched branches (IRF340, NDB505A) has both off at
/// exactly 0 V and shows no capacitance there, and all of it 1 mV higher.
const V_LOW: f64 = 0.1;
/// The drain voltages as shares of the bench voltage, after [`V_LOW`]. The limits hold at a tenth, half and all of it
/// ([`JUDGED`]). The others only guide the fit, and their errors are in the record.
const SHARES: [f64; 5] = [0.03, 0.1, 0.25, 0.5, 1.0];
/// The places of a tenth, half and the full bench voltage in `Plan::v`.
const JUDGED: [usize; 3] = [2, 4, 5];
/// Largest error of Ciss, Coss and Crss at the judged voltages, and of the gate charge.
const LIMITS: [(&str, f64); 4] = [("Ciss", 0.15), ("Coss", 0.35), ("Crss", 0.40), ("Qg", 0.15)];
/// The highest bench voltage, and the one of a model without a breakdown.
const V_TOP: f64 = 400.0;
const V_NO_BREAKDOWN: f64 = 30.0;
/// Rise time of the gate in the charge bench, s.
const T_RAMP: f64 = 1e-4;
/// Largest relative difference of a drain current that the solver's rounding explains.
const DC_ROUNDING: f64 = 1e-12;
/// Overdrive over the record's threshold that sets the load current of the charge bench, V.
const OVERDRIVE: f64 = 0.7;

/// A stored live record: the engine part it places.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Live {
    #[serde(rename = "type")]
    pub ty: String,
    #[serde(default)]
    pub variant: Option<String>,
    pub params: BTreeMap<String, f64>,
    /// the subcircuit pin of drain, gate and source
    #[serde(default)]
    pub pinmap: Vec<usize>,
}

/// What both sides are measured for. Voltages are magnitudes, capacitances in F, charge in C.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Figures {
    pub ciss: Vec<f64>,
    pub coss: Vec<f64>,
    pub crss: Vec<f64>,
    /// gate-drain capacitance with the channel on: what Ciss gains at the gate drive voltage and 0 V on the drain. Read at
    /// the gate: from the drain, the drift resistance divides the signal
    #[serde(default)]
    pub crss_on: f64,
    pub qg: f64,
    /// drain voltage left at the end of the gate ramp, as a share of the supply
    pub on: f64,
}

/// The bench of one part.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Plan {
    pub sgn: f64,
    /// breakdown voltage, none when the model has none up to 800 V
    pub bv: Option<f64>,
    pub v: Vec<f64>,
    pub vg: f64,
    pub id: f64,
}

type Set = BTreeMap<String, f64>;

/// The nodes of the subcircuit's pins: the record's own pin map says which are drain, gate and source, the names of the
/// others decide between source, temperature and open. Returns the nodes, whether a temperature pin is there, and the
/// open ones.
fn nodes_of(names: &[String], map: &[usize]) -> Option<(Vec<String>, bool, Vec<String>)> {
    let &[d, g, s] = map.get(..3)? else { return None };
    if [d, g, s].iter().any(|&k| k >= names.len()) || d == g || g == s || d == s {
        return None;
    }
    let (mut thermal, mut open) = (false, vec![]);
    let nodes = names
        .iter()
        .enumerate()
        .map(|(k, n)| {
            let u = n.to_ascii_uppercase();
            if k == d {
                "d".into()
            } else if k == g {
                "g".into()
            } else if k == s || matches!(role(n), Role::Source | Role::SourceAlias | Role::Bulk) {
                "0".into()
            } else if role(n) == Role::Thermal || u.starts_with("TS") || u.starts_with("TC") || u.starts_with("TJ") {
                thermal = true;
                "t".into()
            } else {
                open.push(format!("x{k}"));
                format!("x{k}")
            }
        })
        .collect();
    Some((nodes, thermal, open))
}

fn im(p: &Plot, name: &str) -> Result<f64, NgFail> {
    let c = p.cget(name).and_then(|c| c.first().copied()).ok_or_else(|| nofail("no current in the AC run"))?;
    Ok(c.1.abs())
}

/// The charge into the gate: the current of its source over the run.
fn charge(t: &[f64], i: &[f64]) -> f64 {
    t.windows(2).zip(i.windows(2)).map(|(t, i)| 0.5 * (i[0] + i[1]) * (t[1] - t[0])).sum::<f64>().abs()
}

/// The breakdown voltage (1 mA) between 60 V and 800 V, through 10 kOhm so the model never carries more than 80 mA.
fn high_breakdown(rig: &mut PinRig, sgn: f64, thermal: bool, open: &[String]) -> Result<Option<f64>, NgFail> {
    let mut src = mos_src(0.0, 0.0, thermal, false, false);
    src[0] = "VD vb 0 DC 0".into();
    src.push("RB vb d 10k".into());
    src.extend(open.iter().map(|x| format!("R{x} {x} 0 1e9")));
    match sweep(rig, "mos breakdown to 800 V", &src, "VD", 0.0, sgn * 810.0, sgn * 10.0) {
        Ok(p) => Ok(p.get("v(d)").zip(p.get("i(vd)")).and_then(|(v, i)| {
            let pts: Vec<(f64, f64)> = v.iter().zip(i).map(|(&v, &i)| (sgn * v, -sgn * i)).collect();
            x_at_level(&pts, 1e-3)
        })),
        Err(f) if f.fatal => Err(f),
        Err(_) => Ok(None),
    }
}

/// The vendor model on the benches. `Plan` is filled on the way.
fn vendor(rig: &mut PinRig, live: &Live, thermal: bool, open: &[String]) -> Result<(Plan, Figures, Option<f64>), NgFail> {
    let sgn = if live.ty == "pmos" { -1.0 } else { 1.0 };
    let with_open = |mut l: Vec<String>| {
        l.extend(open.iter().map(|x| format!("R{x} {x} 0 1e9")));
        l
    };
    let bv = match breakdown(rig, sgn, thermal, open)? {
        Some(b) => Some(b),
        None => high_breakdown(rig, sgn, thermal, open)?,
    };
    let top = bv.map_or(V_NO_BREAKDOWN, |b| (0.5 * b).clamp(1.0, V_TOP));
    let vto = live.params.get("vto").copied().unwrap_or(0.0).abs();
    let kp = live.params.get("kp").copied().unwrap_or(0.1);
    let plan = Plan { sgn, bv, v: std::iter::once(V_LOW).chain(SHARES.iter().map(|s| s * top)).collect(), vg: if vto < 2.0 { 5.0 } else { 10.0 }, id: 0.5 * kp * OVERDRIVE * OVERDRIVE };
    let mut f = Figures::default();
    let w = 2.0 * PI * F_CAP;
    let ac = format!(".ac lin 1 {F_CAP} {F_CAP}");
    for &v in &plan.v {
        let p = rig.run("caps gate", &with_open(mos_src(sgn * v, 0.0, thermal, true, false)), &ac)?;
        f.ciss.push(im(&p, "i(vg)")? / w);
        let p = rig.run("caps drain", &with_open(mos_src(sgn * v, 0.0, thermal, false, true)), &ac)?;
        f.crss.push(im(&p, "i(vg)")? / w);
        f.coss.push(im(&p, "i(vd)")? / w);
    }
    let p = rig.run("caps channel on", &with_open(mos_src(0.0, sgn * plan.vg, thermal, true, false)), &ac)?;
    f.crss_on = im(&p, "i(vg)")? / w - (f.ciss[SHARES.len()] - f.crss[SHARES.len()]);
    let p = rig.run("caps gate resistance", &with_open(mos_src(sgn * top, 0.0, thermal, true, false)), &format!(".ac lin 1 {F_RG} {F_RG}"))?;
    let rg = p.cget("i(vg)").and_then(|c| c.first().copied()).map(|(re, im)| -re / (re * re + im * im)).filter(|r| r.is_finite());
    let mut l = vec![
        format!("VDD dd 0 DC {}", sgn * top),
        format!("RL dd d {}", top / plan.id),
        format!("VG g 0 PWL(0 0 {T_RAMP} {})", sgn * plan.vg),
    ];
    if thermal {
        l.push(format!("VT t 0 DC {T_AMB}"));
    }
    let stop = 1.2 * T_RAMP;
    let p = rig.run("caps gate charge", &with_open(l), &format!(".tran {0} {stop} 0 {0}", stop / 600.0))?;
    let (Some(i), Some(vd)) = (p.get("i(vg)"), p.get("v(d)")) else { return Err(nofail("no gate current in the charge run")) };
    f.qg = charge(&p.x, i);
    f.on = vd.last().map_or(1.0, |v| (v / top).abs());
    Ok((plan, f, rg))
}

/// The finished live part in the engine, on the same benches.
fn engine(live: &Live, p: &Set, plan: &Plan, near: f64) -> Result<Figures, FitError> {
    let part = |pins: [[i32; 2]; 3]| {
        let mut u = json!({ "id": "U1", "type": live.ty, "pins": pins, "p": p });
        if let Some(v) = &live.variant {
            u["variant"] = json!(v);
        }
        u
    };
    let load = |parts: Vec<Value>, labels: Value| {
        let doc = json!({ "bsc": 1, "name": "caps", "parts": parts, "wires": [], "labels": labels });
        bs_engine::load(&doc.to_string()).map_err(|d| d.first().map(|d| d.message.clone()).unwrap_or_default())
    };
    let first = |d: Vec<bs_engine::Diag>| d.first().map(|d| d.message.clone()).unwrap_or_default();
    let mut f = Figures::default();
    let w = 2.0 * PI * F_CAP;
    // a resistor in the return lead of each source reads its current: a thousandth of the largest capacitance's impedance
    let r = 1e-3 / (w * near);
    for &v in &plan.v {
        let c = load(vec![
            json!({ "id": "VD", "type": "vdc", "pins": [[8, 0], [12, 4]], "p": { "v": plan.sgn * v } }),
            json!({ "id": "RD", "type": "res", "pins": [[12, 4], [0, 8]], "p": { "r": r } }),
            json!({ "id": "VG", "type": "vdc", "pins": [[0, 0], [4, 4]], "p": { "v": 0 } }),
            json!({ "id": "RG", "type": "res", "pins": [[4, 4], [0, 8]], "p": { "r": r } }),
            json!({ "id": "G", "type": "gnd", "pins": [[0, 8]] }),
            part([[8, 0], [0, 0], [0, 8]]),
        ], json!([{ "name": "id", "at": [12, 4] }, { "name": "ig", "at": [4, 4] }]))?;
        let of = |src: &str, node: &str| -> Result<f64, FitError> {
            let a = bs_engine::analysis::ac(&c, src, F_CAP, 1.1 * F_CAP, 10).map_err(first)?;
            let s = a.series.iter().find(|s| s.name.eq_ignore_ascii_case(node)).ok_or("no sense voltage in the AC run")?;
            Ok((10f64.powf(s.mag_db[0] / 20.0) * s.phase_deg[0].to_radians().sin()).abs() / (w * r))
        };
        f.ciss.push(of("VG", "V(ig)")?);
        f.crss.push(of("VD", "V(ig)")?);
        f.coss.push(of("VD", "V(id)")?);
    }
    let top = *plan.v.last().unwrap_or(&30.0);
    let stop = 1.2 * T_RAMP;
    let c = load(vec![
        json!({ "id": "VDD", "type": "vdc", "pins": [[16, 0], [0, 8]], "p": { "v": plan.sgn * top } }),
        json!({ "id": "RL", "type": "res", "pins": [[16, 0], [8, 0]], "p": { "r": top / plan.id } }),
        json!({ "id": "VG", "type": "vpwl", "pins": [[0, 0], [0, 8]], "p": { "points": [[0, 0], [T_RAMP, plan.sgn * plan.vg]] } }),
        json!({ "id": "G", "type": "gnd", "pins": [[0, 8]] }),
        json!({ "id": "RD", "type": "res", "pins": [[8, 0], [0, 8]], "p": { "r": 1e12 } }),
        part([[8, 0], [0, 0], [0, 8]]),
    ], json!([]))?;
    let t = bs_engine::analysis::tran(&c, stop, stop / 600.0).map_err(first)?;
    let s = |n: &str| t.series.iter().find(|s| s.name.eq_ignore_ascii_case(n)).map(|s| &s.values);
    f.qg = charge(&t.t, s("I(VG)").ok_or("no gate current in the charge run")?);
    f.on = s("I(RD)").and_then(|i| i.last()).map_or(1.0, |i| (i * 1e12 / top).abs());
    Ok(f)
}

/// Drain currents of the live part over gate and drain voltages, forward and reverse: what the record's threshold, KP and
/// lambda give.
fn dc_currents(live: &Live, p: &Set) -> Result<Vec<f64>, FitError> {
    let sgn = if live.ty == "pmos" { -1.0 } else { 1.0 };
    let vto = live.params.get("vto").copied().unwrap_or(0.0).abs();
    let mut out = vec![];
    for (vgs, vds) in [(vto - 0.3, 5.0), (vto + 0.01, 5.0), (vto + 0.05, 5.0), (vto + 0.5, 5.0), (vto + 0.5, 0.1), (5.0, 0.1), (10.0, 0.1), (10.0, 5.0), (0.0, -0.6), (0.0, 20.0)] {
        let mut u = json!({ "id": "U1", "type": live.ty, "pins": [[8, 0], [0, 0], [0, 8]], "p": p });
        if let Some(v) = &live.variant {
            u["variant"] = json!(v);
        }
        let doc = json!({ "bsc": 1, "name": "caps", "wires": [], "labels": [], "parts": [
            { "id": "VD", "type": "vdc", "pins": [[8, 0], [0, 8]], "p": { "v": sgn * vds } },
            { "id": "VG", "type": "vdc", "pins": [[0, 0], [0, 8]], "p": { "v": sgn * vgs } },
            { "id": "G", "type": "gnd", "pins": [[0, 8]] }, u] });
        let m = |d: Vec<bs_engine::Diag>| d.first().map(|d| d.message.clone()).unwrap_or_default();
        let c = bs_engine::load(&doc.to_string()).map_err(m)?;
        let op = bs_engine::analysis::op(&c).map_err(m)?;
        let k = op.part_ids.iter().position(|i| i == "U1").ok_or("no part in the operating point")?;
        out.push(op.pin_i[k][0]);
    }
    Ok(out)
}

/// Weighted least squares of `c * g(k)` to `y` in relative error: the factor and the sum of squares.
fn scale(g: &[f64], y: &[f64], w: &[f64]) -> (f64, f64) {
    let (mut a, mut b) = (0.0, 0.0);
    for ((g, y), w) in g.iter().zip(y).zip(w) {
        let r = g / y;
        a += w * r * r;
        b += w * r;
    }
    let c = if a > 0.0 { (b / a).max(0.0) } else { 0.0 };
    (c, g.iter().zip(y).zip(w).map(|((g, y), w)| w * (c * g / y - 1.0).powi(2)).sum())
}

/// The VDMOS gate-drain capacitance over the drain voltage at zero gate voltage, and with the gate `on.0` above the drain:
/// cgdmin, cgdmax, a.
fn fit_crss(v: &[f64], c: &[f64], w: &[f64], on: Option<(f64, f64)>) -> (f64, f64, f64) {
    let c: Vec<f64> = c.iter().copied().chain(on.map(|o| o.1)).collect();
    let w: Vec<f64> = w.iter().copied().chain(on.map(|_| 1.0)).collect();
    let mut best = (f64::MAX, 0.0, 0.0, 1.0);
    for k in 0..=120 {
        let a = 10f64.powf(-2.0 + k as f64 / 30.0);
        // at(v) = min + s (pi/2 - atan(a v)), min and s not below zero
        let g: Vec<f64> = v.iter().map(|v| PI / 2.0 - (a * v).atan()).chain(on.map(|o| PI / 2.0 + (a * o.0).tanh())).collect();
        for m in 0..=60 {
            // the floor as a share of the smallest value measured
            let lo = c.iter().cloned().fold(f64::MAX, f64::min) * m as f64 / 60.0;
            let (mut sa, mut sb) = (0.0, 0.0);
            for ((g, c), w) in g.iter().zip(&c).zip(&w) {
                sa += w * (g / c) * (g / c);
                sb += w * (g / c) * (1.0 - lo / c);
            }
            let s = if sa > 0.0 { (sb / sa).max(0.0) } else { 0.0 };
            let e: f64 = g.iter().zip(&c).zip(&w).map(|((g, c), w)| w * ((lo + s * g) / c - 1.0).powi(2)).sum();
            if e < best.0 {
                best = (e, lo, s, a);
            }
        }
    }
    let (_, lo, s, a) = best;
    (lo, lo + s * (1.0 + PI / 2.0), a)
}

/// A junction capacitance over the drain voltage: the value at 0 V, the potential and the grading.
fn fit_junction(v: &[f64], c: &[f64], w: &[f64]) -> (f64, f64, f64) {
    let mut best = (f64::MAX, 0.0, JUNCTION_PB, JUNCTION_MJ);
    if c.iter().any(|c| *c <= 0.0) {
        return (0.0, JUNCTION_PB, JUNCTION_MJ);
    }
    for i in 0..=60 {
        let pb = 0.1 * 10f64.powf(i as f64 / 20.0);
        for j in 0..=32 {
            let mj = 0.1 + 0.025 * j as f64;
            let g: Vec<f64> = v.iter().map(|v| (1.0 + v / pb).powf(-mj)).collect();
            let (c0, e) = scale(&g, c, w);
            if e < best.0 {
                best = (e, c0, pb, mj);
            }
        }
    }
    (best.1, best.2, best.3)
}

fn less(a: &[f64], b: &[f64]) -> Vec<f64> {
    a.iter().zip(b).map(|(a, b)| a - b).collect()
}

/// The capacitances beside the record's own values: Crss as the gate-drain curve, Ciss less Crss as `cgs`, Coss less Crss
/// as the drain junction. `other` is the weight of the voltages without a limit, `on` whether the channel-on capacitance
/// takes part: a curve of three values cannot follow every model everywhere.
fn curve_set(live: &Live, v: &[f64], vg: f64, f: &Figures, rg: Option<f64>, other: f64, on: bool) -> Set {
    let w: Vec<f64> = (0..v.len()).map(|k| if JUDGED.contains(&k) { 1.0 } else { other }).collect();
    let (cmin, cmax, a) = fit_crss(v, &f.crss, &w, Some((vg, f.crss_on)).filter(|o| on && o.1 > 0.0));
    let (cj, pb, mj) = fit_junction(v, &less(&f.coss, &f.crss), &w);
    let cgs = scale(&vec![1.0; v.len()], &less(&f.ciss, &f.crss), &w).0;
    let mut p = live.params.clone();
    for (k, x) in [("cgs", cgs), ("cgdmin", cmin), ("cgdmax", cmax), ("a", a), ("cbd", cj), ("pb", pb), ("mj", mj)] {
        p.insert(k.into(), sig(x));
    }
    if let Some(r) = rg.filter(|r| *r > 1e-3) {
        p.insert("rg".into(), sig(r));
    }
    p
}

/// What the app gives a placed level 1 power MOSFET that says nothing about its capacitances.
fn as_placed(live: &Live) -> Set {
    let mut p = live.params.clone();
    if !matches!(live.variant.as_deref(), Some("power" | "gan" | "sic")) {
        return p;
    }
    let (cgs, cgd) = if live.ty == "pmos" { (1e-9, 1e-10) } else { (1.5e-9, 1.5e-10) };
    p.entry("cgs".into()).or_insert(cgs);
    p.entry("cgd".into()).or_insert(cgd);
    p
}

/// Relative errors of the live part against the vendor model: Ciss, Coss and Crss at each voltage, and the gate charge.
#[derive(Clone, Debug, Serialize)]
struct Errors {
    ciss: Vec<f64>,
    coss: Vec<f64>,
    crss: Vec<f64>,
    qg: f64,
}

impl Errors {
    fn of(ours: &Figures, theirs: &Figures) -> Errors {
        let e = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| sig(a / b - 1.0)).collect::<Vec<_>>();
        Errors { ciss: e(&ours.ciss, &theirs.ciss), coss: e(&ours.coss, &theirs.coss), crss: e(&ours.crss, &theirs.crss), qg: sig(ours.qg / theirs.qg - 1.0) }
    }
    /// The largest error of each figure in the order of [`LIMITS`]. A figure without a number is infinitely wrong.
    fn worst(&self) -> [f64; 4] {
        let w = |e: &[f64]| JUDGED.iter().map(|&k| e.get(k).copied().filter(|x| x.is_finite()).map_or(f64::INFINITY, f64::abs)).fold(0.0, f64::max);
        [w(&self.ciss), w(&self.coss), w(&self.crss), if self.qg.is_finite() { self.qg.abs() } else { f64::INFINITY }]
    }
    /// The figures over their limit.
    fn over(&self) -> Vec<String> {
        self.worst().iter().zip(LIMITS).filter(|(e, (_, l))| *e > l).map(|(e, (n, _))| format!("{n} {:.0} %", 100.0 * e)).collect()
    }
}

/// Whether a part gets its capacitances: `within` every limit, or `better` than today's generic values in at least one
/// figure and worse in none. Otherwise it is `kept` as it is.
fn verdict(new: &Errors, now: &Errors) -> &'static str {
    let (n, o) = (new.worst(), now.worst());
    if new.over().is_empty() {
        "within"
    } else if n.iter().zip(&o).all(|(n, o)| n <= o) && n.iter().zip(&o).any(|(n, o)| n < o) {
        "better"
    } else {
        "kept"
    }
}

/// Measure one part and try the sets on it.
pub(crate) fn measure_caps(job: &EquivJob, rig: &mut PinRig, pins: &[String], live: &Live) -> Result<EquivOut, NgFail> {
    let Some((nodes, thermal, open)) = nodes_of(pins, &live.pinmap) else {
        return Ok(EquivOut::rejected(job, "caps-pins", "the record has no drain, gate and source pin"));
    };
    rig.nodes = nodes;
    let (plan, theirs, rg) = vendor(rig, live, thermal, &open)?;
    let base = dc_currents(live, &live.params).map_err(|m| nofail(&m))?;
    let near = theirs.ciss.iter().chain(&theirs.coss).cloned().fold(1e-13, f64::max);
    let run = |p: &Set| engine(live, p, &plan, near).map(|f| Errors::of(&f, &theirs)).map_err(|m| nofail(&m));
    let now = run(&as_placed(live))?;
    // the fit whose worst figure is smallest against its limit
    let mut best: Option<(f64, Set, Errors)> = None;
    for (other, on) in [(1.0, true), (1.0, false), (0.1, true), (0.1, false)] {
        let p = curve_set(live, &plan.v, plan.vg, &theirs, rg, other, on);
        let e = run(&p)?;
        let score = e.worst().iter().zip(LIMITS).map(|(e, (_, l))| e / l).fold(0.0, f64::max);
        if best.as_ref().is_none_or(|b| score < b.0) {
            best = Some((score, p, e));
        }
    }
    let Some((_, p, e)) = best else { return Err(nofail("no fit")) };
    // the record's DC behaviour must come out of the finished part: bit for bit without `rg`, and with it to the rounding of
    // the solver, which has one node more
    let dc = dc_currents(live, &p).map_err(|m| nofail(&m))?;
    // the same without `rg`: the gate node it adds is the only change the DC matrix sees
    let mut no_rg = p.clone();
    no_rg.remove("rg");
    let bare = dc_currents(live, &no_rg).map_err(|m| nofail(&m))?;
    let dc_same_no_rg = base.iter().zip(&bare).all(|(a, b)| a.to_bits() == b.to_bits());
    let dc_off = base.iter().zip(&dc).map(|(a, b)| if a.to_bits() == b.to_bits() { 0.0 } else { (b / a - 1.0).abs() }).collect::<Vec<_>>();
    let dc_same = dc_same_no_rg && dc_off.iter().all(|e| *e < DC_ROUNDING);
    let group = if dc_same { verdict(&e, &now) } else { "kept" };
    let at = |x: &[f64]| JUDGED.iter().filter_map(|&k| x.get(k)).map(|x| (x * 1e4).round() / 1e4).collect::<Vec<_>>();
    let mut caps = json!({ "at": at(&plan.v), "vg": plan.vg, "ciss": at(&e.ciss), "coss": at(&e.coss), "crss": at(&e.crss), "qg": (e.qg * 1e4).round() / 1e4 });
    let over = e.over();
    let why = if !dc_same {
        "the capacitances would change the drain current".to_string()
    } else {
        format!("over the limit: {}", over.join(", "))
    };
    if !over.is_empty() {
        caps["over"] = json!(over);
    }
    let add: Set = if group == "kept" { Set::new() } else { p.iter().filter(|(k, _)| !live.params.contains_key(*k)).map(|(k, v)| (k.clone(), *v)).collect() };
    Ok(EquivOut {
        id: job.id.clone(),
        mpn: job.mpn.clone(),
        kind: job.kind.clone(),
        status: "fit".into(),
        family: "caps".into(),
        equiv: Some(json!({ "group": group, "why": why, "add": add, "caps": caps, "plan": plan, "vendor": theirs, "rg": rg, "p": p, "err": e, "now": now, "dc_same": dc_same, "dc_same_no_rg": dc_same_no_rg, "dc_off": dc_off, "dc": base })),
        ..Default::default()
    })
}

// ------------------------------------------------------------------------------------------------------ run

/// The driver -> worker line.
#[derive(Serialize, Deserialize)]
struct CapsJob {
    job: EquivJob,
    live: Live,
}

/// A part whose raw vendor text stopped ngspice goes once more on a fresh worker with the converted text only, the text
/// its DC fit may come from (as `models generic` does). None when the converted text has already run.
fn converted_rerun(j: &CapsJob, o: &EquivOut) -> Option<CapsJob> {
    let died = o.dead || ["no-run", "hang", "crash"].iter().any(|r| o.reason.starts_with(r));
    (o.status != "fit" && died && !j.job.native_only && !o.reason.contains("(Native)")).then(|| CapsJob { job: EquivJob { native_only: true, ..j.job.clone() }, live: j.live.clone() })
}

/// `bspice models caps-worker`: one job per stdin line, one `@@<EquivOut>` line back.
pub fn worker_main() -> i32 {
    use std::io::{BufRead, Write};
    let mut w = crate::equiv::EquivWorker::new(crate::catalog::default_search_dirs());
    let mut out = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let Ok(j) = serde_json::from_str::<CapsJob>(&line) else { continue };
        w.live = Some(j.live);
        let o = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| w.run(&j.job))).unwrap_or_else(|_| EquivOut::rejected(&j.job, "panic", "the bench panicked on this model"));
        let told = writeln!(out, "@@{}", serde_json::to_string(&o).unwrap_or_default()).and_then(|()| out.flush());
        if w.dead || told.is_err() {
            return 3;
        }
    }
    0
}

/// `bspice models caps`: measure the parts of `--ids`, one line per part in `<out>/records.jsonl`; `--resume` keeps the
/// lines that are there.
pub fn cmd(opts: &[(String, String)], flags: &[String]) -> i32 {
    use std::io::Write;
    use std::sync::{mpsc::channel, Arc, Mutex};
    let opt = |n: &str| opts.iter().rev().find(|(k, _)| k == n).map(|(_, v)| v.clone());
    let fail = |m: String| {
        eprintln!("bspice models caps: {m}");
        1
    };
    let undo = flags.iter().any(|f| f == "undo");
    if undo || opt("merge").is_some() {
        // never the default catalogue: the store to change is named
        let Some(dir) = opt("catalog") else { return fail("pass --catalog <copy of the catalogue>.".into()) };
        return match caps_merge::edit_store(std::path::Path::new(&dir), opt("merge").filter(|_| !undo).as_ref().map(std::path::Path::new)) {
            Ok(m) => {
                println!("models caps: {m}");
                0
            }
            Err(e) => fail(e.into()),
        };
    }
    let (Some(ids), Some(out)) = (opt("ids"), opt("out").map(std::path::PathBuf::from)) else { return fail("pass --ids <file> and --out <folder>.".into()) };
    let Some(dir) = opt("catalog").map(std::path::PathBuf::from).or_else(crate::catalog::Catalog::find_default) else { return fail("pass --catalog <folder>.".into()) };
    let cat = match crate::catalog::Catalog::open(&dir) {
        Ok(c) => c,
        Err(e) => return fail(e),
    };
    let text = match std::fs::read_to_string(&ids) {
        Ok(t) => t,
        Err(e) => return fail(format!("cannot read {ids}: {e}.")),
    };
    let resume = flags.iter().any(|f| f == "resume");
    let limit = Duration::from_secs(opt("job-timeout").and_then(|s| s.parse().ok()).unwrap_or(120));
    let workers: usize = opt("jobs").and_then(|s| s.parse().ok()).unwrap_or(2);
    if let Err(e) = std::fs::create_dir_all(&out) {
        return fail(format!("cannot create {}: {e}.", out.display()));
    }
    let file = out.join("records.jsonl");
    let done: std::collections::HashSet<String> = if resume {
        std::fs::read_to_string(&file).unwrap_or_default().lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter_map(|v| v["id"].as_str().map(String::from)).collect()
    } else {
        Default::default()
    };
    let mut want: std::collections::HashSet<String> = text.split_whitespace().map(String::from).collect();
    let asked = want.len();
    want.retain(|i| !done.contains(i));
    let mut jobs = vec![];
    for kind in cat.kinds() {
        let params = crate::pool::load_shards(&cat.dir.join("model-params"), &kind);
        for e in cat.entries(&kind).unwrap_or_default() {
            if !want.contains(&e.id) {
                continue;
            }
            let Some(live) = params.get(&e.id).filter(|r| r["class"] == "approx" && matches!(r["type"].as_str(), Some("nmos" | "pmos"))).and_then(|r| serde_json::from_value::<Live>(r.clone()).ok()) else { continue };
            let Some(path) = cat.path_of(&e) else { continue };
            want.remove(&e.id);
            jobs.push(CapsJob { job: EquivJob { id: e.id.clone(), mpn: e.mpn.clone(), kind: e.kind.clone(), path, line: e.line, native_only: false, mode: "caps".into() }, live });
        }
    }
    jobs.sort_by(|a, b| (&a.job.path, a.job.line).cmp(&(&b.job.path, b.job.line)));
    let total = jobs.len();
    eprintln!("models caps: {asked} asked, {} already there, {} with no fitted MOSFET record, {total} to run with {workers} workers -> {}", done.len(), want.len(), out.display());
    let mut f = match std::fs::OpenOptions::new().create(true).write(true).append(resume).truncate(!resume).open(&file) {
        Ok(f) => f,
        Err(e) => return fail(format!("cannot write {}: {e}.", file.display())),
    };
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => return fail(format!("cannot find this program: {e}.")),
    };
    let queue = Arc::new(Mutex::new(jobs.into_iter().collect::<std::collections::VecDeque<_>>()));
    let (tx, rx) = channel::<EquivOut>();
    for _ in 0..workers.max(1) {
        let (q, tx, exe) = (queue.clone(), tx.clone(), exe.clone());
        std::thread::spawn(move || {
            let args = ["models".to_string(), "caps-worker".to_string()];
            let mut cur = None;
            let mut again: Option<(CapsJob, String)> = None;
            loop {
                // the raw text's reason, when `j` is the rerun on the converted text
                let (j, raw) = match again.take() {
                    Some((j, w)) => (j, Some(w)),
                    None => match crate::pool::lock(&q).pop_front() {
                        Some(j) => (j, None),
                        None => break,
                    },
                };
                let line = serde_json::to_string(&j).unwrap_or_default();
                // a worker that ended after its last part is replaced once
                let mut sent = false;
                for _ in 0..2 {
                    if cur.is_none() {
                        cur = crate::generic::spawn_worker(&exe, &args);
                    }
                    sent = cur.as_mut().is_some_and(|c| writeln!(c.stdin, "{line}").and_then(|_| c.stdin.flush()).is_ok());
                    if sent {
                        break;
                    }
                    crate::generic::retire(&mut cur);
                }
                let got = if sent { cur.as_ref().map(|c| c.rx.recv_timeout(limit)) } else { None };
                let mut o = match got {
                    Some(Ok(Some(s))) => serde_json::from_str(&s).unwrap_or_else(|e| EquivOut::rejected(&j.job, "no-run", format!("unreadable answer: {e}"))),
                    Some(Err(std::sync::mpsc::RecvTimeoutError::Timeout)) => EquivOut::rejected(&j.job, "hang", format!("no answer in {} s", limit.as_secs())),
                    Some(_) => EquivOut::rejected(&j.job, "crash", "the simulator stopped on this model"),
                    None => EquivOut::rejected(&j.job, "no-run", "the worker did not start"),
                };
                if o.dead || o.reason.starts_with("hang") || o.reason.starts_with("crash") {
                    crate::generic::retire(&mut cur);
                }
                if let Some(j) = converted_rerun(&j, &o) {
                    again = Some((j, std::mem::take(&mut o.reason)));
                    continue;
                }
                if let Some(w) = raw.filter(|_| o.status != "fit") {
                    o.reason = format!("{w}; converted text: {}", o.reason);
                }
                if tx.send(o).is_err() {
                    break;
                }
            }
            crate::generic::retire(&mut cur);
        });
    }
    drop(tx);
    let mut n = 0;
    let mut groups = BTreeMap::new();
    for o in rx {
        n += 1;
        if let Err(e) = writeln!(f, "{}", serde_json::to_string(&o).unwrap_or_default()).and_then(|()| f.flush()) {
            return fail(format!("cannot write {}: {e}.", file.display()));
        }
        let group = o.equiv.as_ref().and_then(|e| e["group"].as_str()).unwrap_or("not measured").to_string();
        println!("models caps: [{n}/{total}] id={} mpn={} {group} ms={} {}", o.id, o.mpn, o.ms, o.reason.lines().next().unwrap_or(""));
        *groups.entry(group).or_insert(0usize) += 1;
    }
    println!("models caps: {}", groups.iter().map(|(g, n)| format!("{g} {n}")).collect::<Vec<_>>().join(", "));
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Errors with the same size at every voltage.
    fn err(ciss: f64, coss: f64, crss: f64, qg: f64) -> Errors {
        Errors { ciss: vec![ciss; 6], coss: vec![coss; 6], crss: vec![crss; 6], qg }
    }

    /// The raw text's failure is followed by one run of the converted text, a failure of that by nothing.
    #[test]
    fn a_failed_raw_text_reruns_on_the_converted_one_once() {
        let job = EquivJob { id: "a".into(), mpn: "A".into(), kind: "nmos".into(), path: "a.lib".into(), line: 1, native_only: false, mode: "caps".into() };
        let live = Live { ty: "nmos".into(), variant: None, params: BTreeMap::new(), pinmap: vec![0, 1, 2] };
        let j = CapsJob { job, live };
        let out = |r: &str| EquivOut::rejected(&j.job, "no-run", r);
        let again = converted_rerun(&j, &out("load (Ltpsa): mos breakdown: Error: no such function 'arctan'")).unwrap();
        assert!(again.job.native_only);
        assert!(converted_rerun(&again, &out("timeout (Native): mos breakdown")).is_none());
        assert!(converted_rerun(&j, &out("run (Native): caps gate charge")).is_none());
        assert!(converted_rerun(&j, &EquivOut::rejected(&j.job, "caps-pins", "no gate")).is_none());
    }

    /// Within the limits it is applied. Over one, only when no figure is worse than today's and one is better.
    #[test]
    fn a_part_over_a_limit_must_beat_the_generic_values_everywhere() {
        let now = err(1.1, 0.9, 2.7, 0.7);
        assert_eq!(verdict(&err(0.15, -0.35, 0.40, -0.15), &now), "within");
        assert_eq!(verdict(&err(0.2, 0.1, 0.1, 0.1), &now), "better");
        assert_eq!(verdict(&err(0.1, 0.1, 0.1, -0.8), &now), "kept");
        assert_eq!(verdict(&err(f64::NAN, 0.1, 0.1, 0.1), &now), "kept");
        assert_eq!(verdict(&err(0.2, 0.1, 0.1, 0.1), &err(0.2, 0.1, 0.1, 0.1)), "kept");
        assert_eq!(err(0.2, 0.1, -0.5, 0.1).over(), ["Ciss 20 %", "Crss 50 %"]);
    }

    /// The gate-drain curve is found again from its own values.
    #[test]
    fn the_curve_fit_returns_the_curve() {
        let v = [0.1, 3.0, 10.0, 25.0, 50.0, 100.0];
        let (cmin, cmax, a) = (2e-11, 1e-9, 0.464158883);
        let s = (cmax - cmin) / (1.0 + PI / 2.0);
        let c: Vec<f64> = v.iter().map(|v: &f64| cmax - s - s * (a * v).atan()).collect();
        let (lo, hi, k) = fit_crss(&v, &c, &[1.0; 6], None);
        for v in v {
            let s2 = (hi - lo) / (1.0 + PI / 2.0);
            let (want, got) = (cmax - s - s * (a * v).atan(), hi - s2 - s2 * (k * v).atan());
            assert!((got / want - 1.0).abs() < 0.03, "{got:e} F at {v} V, wanted {want:e} F");
        }
    }
}
