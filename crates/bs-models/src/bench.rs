//! Device-class test benches. One description per bench produces both the ngspice deck (vendor
//! model as DUT) and the equivalent `.bsc` circuit for our engine (mapped / fitted part as DUT),
//! so both simulators see exactly the same circuit and sweep.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

use crate::text::fmt_num;

#[derive(Clone, Debug)]
pub enum Src {
    Dc(f64),
    /// DC value with `AC 1`.
    Ac(f64),
    Pulse { v1: f64, v2: f64, td: f64, tr: f64, pw: f64, per: f64 },
}

#[derive(Clone, Debug)]
pub enum El {
    V { name: String, p: String, n: String, src: Src },
    /// ngspice convention: current flows from `p` through the source to `n` (it enters node `n`).
    I { name: String, p: String, n: String, dc: f64, ac: bool },
    R { name: String, a: String, b: String, r: f64 },
    L { name: String, a: String, b: String, l: f64 },
    C { name: String, a: String, b: String, c: f64 },
    /// The device under test on these nodes (order: the SPICE instance order of the class).
    Dut { nodes: Vec<String> },
}

#[derive(Clone, Debug)]
pub enum Ana {
    Op,
    Dc { src: String, start: f64, stop: f64, step: f64 },
    Ac { f1: f64, f2: f64, ppd: u32 },
    Tran { step: f64, stop: f64 },
    /// Transient from zero initial conditions (`uic`): oscillators without a DC operating point.
    TranUic { step: f64, stop: f64 },
}

impl Ana {
    pub fn card(&self) -> String {
        match self {
            Ana::Op => ".op".into(),
            Ana::Dc { src, start, stop, step } => format!(".dc {src} {} {} {}", fmt_num(*start), fmt_num(*stop), fmt_num(*step)),
            Ana::Ac { f1, f2, ppd } => format!(".ac dec {ppd} {} {}", fmt_num(*f1), fmt_num(*f2)),
            Ana::Tran { step, stop } => format!(".tran {} {}", fmt_num(*step), fmt_num(*stop)),
            Ana::TranUic { step, stop } => format!(".tran {} {} uic", fmt_num(*step), fmt_num(*stop)),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Bench {
    pub name: String,
    pub els: Vec<El>,
    pub ana: Ana,
    /// `.options` for ngspice (and the same reltol for our engine).
    pub reltol: f64,
}

fn v(name: &str, p: &str, n: &str, src: Src) -> El {
    El::V { name: name.into(), p: p.into(), n: n.into(), src }
}
fn r(name: &str, a: &str, b: &str, val: f64) -> El {
    El::R { name: name.into(), a: a.into(), b: b.into(), r: val }
}
fn dut(nodes: &[&str]) -> El {
    El::Dut { nodes: nodes.iter().map(|s| s.to_string()).collect() }
}

/// The SPICE instance line of the DUT: `prefix` D/Q/M/J/X, `model` its name.
pub fn dut_line(prefix: char, nodes: &[String], model: &str) -> String {
    format!("{}DUT {} {}", prefix, nodes.join(" "), model)
}

/// Graded convergence retries. Level 0 is the bench as written; each further level relaxes the
/// options and, where it helps, changes the sweep without changing what is measured:
/// 1. Gear integration, gmin 1e-10, rshunt 1e12 (every node gets 1 TΩ to ground), reltol 1e-3, higher
///    iteration limits;
/// 2. as 1 with gmin 1e-9 / rshunt 1e9, DC sweeps run from the other end (the plot is turned back
///    afterwards), transients with a 10x smaller maximum step;
/// 3. (after a timeout) as 1 with reltol 3e-3 and a 4x coarser sweep / 5x coarser time step;
/// 5. as 2 with cshunt 1e-15 (a capacitance on every node), the last resort after 2 failed with a convergence error.
///    It is not part of level 2: with it the LT op-amp macros whose swing sweep converged only at level 2 (LTC2058, LTC6404,
///    LT6106 ...) failed or ran past the time limit, which killed the worker and the whole part went broken.
pub const RELAX_LADDER: [u8; 4] = [0, 1, 2, 5];
pub const RELAX_LADDER_TIMEOUT: [u8; 2] = [3, 2];

/// The bench at relax `level` (None for level 0 or a level that cannot change it), its `.options`
/// line, whether the DC sweep is reversed, and a short description for the status record.
pub fn relaxed(b: &Bench, level: u8) -> Option<(Bench, String, bool, &'static str)> {
    let mut nb = b.clone();
    let rt = |min: f64| fmt_num(b.reltol.max(min));
    let base = |rtol: String, gmin: &str, rshunt: &str| format!(".options reltol={rtol} abstol=1e-10 vntol=1e-5 gmin={gmin} rshunt={rshunt} itl1=1000 itl2=500 itl4=50 method=gear");
    match level {
        1 => Some((nb, base(rt(1e-3), "1e-10", "1e12"), false, "gear, gmin 1e-10, rshunt 1e12, reltol 1e-3")),
        2 => {
            let mut rev = false;
            match &mut nb.ana {
                Ana::Dc { start, stop, step, .. } => {
                    std::mem::swap(start, stop);
                    *step = -*step;
                    rev = true;
                }
                Ana::Tran { step, .. } => *step /= 10.0,
                _ => {}
            }
            Some((nb, base(rt(1e-3), "1e-9", "1e9"), rev, "gear, gmin 1e-9, rshunt 1e9, reversed sweep / 10x finer step"))
        }
        5 => {
            let (nb, opts, rev, _) = relaxed(b, 2)?;
            // (cshunt 1 fF: a macro with several DC solutions and a stiff characteristic -- Vishay VDR / Siemens SIOV
            // varistors behind 1 Mohm shunts -- failed "singular matrix" in the transient fallback of the operating
            // point; with a capacitance on every node it settles)
            Some((nb, format!("{opts} cshunt=1e-15"), rev, "gear, gmin 1e-9, rshunt 1e9, cshunt 1f, reversed sweep / 10x finer step"))
        }
        3 => {
            match &mut nb.ana {
                Ana::Dc { start, stop, step, .. } => {
                    if ((*stop - *start) / *step).abs() > 40.0 {
                        *step *= 4.0;
                    }
                }
                Ana::Tran { step, .. } => *step *= 5.0,
                _ => {}
            }
            Some((nb, base(rt(3e-3), "1e-10", "1e12"), false, "coarse: gear, reltol 3e-3, 4x coarser sweep"))
        }
        _ => None,
    }
}

/// Where the last-resort split of a DC sweep runs from: the swept source's own DC value (mid-supply,
/// where the operating point is easy), snapped to the bench's sweep grid so both halves stay on the
/// grid of the plain bench. None when the DC value is not strictly inside the sweep (a bench that
/// sweeps from its own DC value, such as the diode's reverse 0 to -135 V, is never split).
fn split_plan(b: &Bench) -> Option<(String, f64, f64, f64, f64)> {
    let Ana::Dc { src, start, stop, step } = &b.ana else { return None };
    let v0 = b.els.iter().find_map(|e| match e {
        El::V { name, src: Src::Dc(x), .. } if name == src => Some(*x),
        _ => None,
    })?;
    let (lo, hi) = if start < stop { (*start, *stop) } else { (*stop, *start) };
    if !(v0 > lo + step.abs() && v0 < hi - step.abs()) {
        return None;
    }
    let last_k = (((stop - start) / step) + 1e-9).floor() as i64;
    if last_k < 2 {
        return None;
    }
    let k = ((v0 - start) / step).round() as i64;
    let v = start + k.clamp(1, last_k - 1) as f64 * step;
    Some((src.clone(), v, *start, *stop, *step))
}

/// Last convergence retry of a DC sweep that starts at a hard point (an op-amp input driven 0.5 V
/// past the rails): two sweeps from the split point `v` (see [`split_plan`]) out to each end, run with
/// the level-1 options and joined. None when the sweep has no such point.
///
/// The first half is stepped from the sweep's own start (the easy end) to `v`, so the split point is
/// reached warm, not solved cold; `split_agrees` then checks the cold start of the second half at `v`
/// against that last point. When the start itself is the hard point, [`split_sweep_cold`] runs both
/// halves cold from `v` instead.
///
/// Returns (first half start -> v, second half v -> stop, level-1 options).
pub fn split_sweep(b: &Bench) -> Option<(Bench, Bench, String)> {
    let (src, v, start, stop, step) = split_plan(b)?;
    let mut a = b.clone();
    a.ana = Ana::Dc { src: src.clone(), start, stop: v, step };
    let mut c = b.clone();
    c.ana = Ana::Dc { src, start: v, stop, step };
    let (_, opts, _, _) = relaxed(b, 1)?;
    Some((a, c, opts))
}

/// The earlier last resort, both halves cold from the split point: the first runs from `v` back to
/// the sweep's start (reverse, to be turned round by [`join_split`]) and the second from `v` to the
/// far end. Used only when the warm first half of [`split_sweep`] cannot run because the sweep's
/// start is the hard point.
pub fn split_sweep_cold(b: &Bench) -> Option<(Bench, Bench, String)> {
    let (src, v, start, stop, step) = split_plan(b)?;
    let mut a = b.clone();
    a.ana = Ana::Dc { src: src.clone(), start: v, stop: start, step: -step };
    let mut c = b.clone();
    c.ana = Ana::Dc { src, start: v, stop, step };
    let (_, opts, _, _) = relaxed(b, 1)?;
    Some((a, c, opts))
}

/// True when the first half's last point (the split point reached warm from the sweep's start) and
/// the second half's first point (the split point started cold) are the same operating point, to the
/// verification tolerances (V: 1e-6 V or 1e-6 rel; I: 1e-9 A or 1e-6 rel). A cold start that lands
/// on another branch fails this, and the warm join is not returned.
pub fn split_agrees(a: &crate::ng::Plot, c: &crate::ng::Plot) -> bool {
    let mut n = 0usize;
    for (k, va) in &a.v {
        let (Some(&x), Some(vc)) = (va.last(), c.v.get(k)) else { continue };
        let Some(&y) = vc.first() else { continue };
        let (abs_tol, rel): (f64, f64) = if k.starts_with("i(") { (1e-9, 1e-6) } else { (1e-6, 1e-6) };
        if (x - y).abs() > abs_tol.max(rel * y.abs()) {
            return false;
        }
        n += 1;
    }
    n > 0
}

/// Join the two halves of a split sweep into one plot in the original sweep order. `a` is the first
/// half handed in reverse order (from the split point back to the sweep's start, as the cold halves
/// run it); it is turned round here. `c` starts at the split point, whose second copy is dropped.
pub fn join_split(mut a: crate::ng::Plot, c: crate::ng::Plot) -> crate::ng::Plot {
    a.reverse();
    for (k, v) in a.v.iter_mut() {
        if let Some(cv) = c.v.get(k) {
            v.extend(cv.iter().skip(1));
        }
    }
    a.v.retain(|k, _| c.v.contains_key(k));
    a.x.extend(c.x.iter().skip(1));
    a
}

impl Bench {
    /// ngspice lines with another `.options` line (graded retries).
    pub fn spice_lines_opts(&self, dut_prefix: char, model: &str, opts: &str) -> Vec<String> {
        let mut l = self.spice_lines(dut_prefix, model);
        l[0] = opts.to_string();
        l
    }

    /// ngspice lines (without title, DUT definitions and `.end`).
    pub fn spice_lines(&self, dut_prefix: char, model: &str) -> Vec<String> {
        let mut out = vec![format!(".options reltol={} itl1=500 itl2=200", fmt_num(self.reltol))];
        for e in &self.els {
            out.push(match e {
                El::V { name, p, n, src } => format!("{name} {p} {n} {}", src_text(src)),
                El::I { name, p, n, dc, ac } => format!("{name} {p} {n} DC {}{}", fmt_num(*dc), if *ac { " AC 1" } else { "" }),
                El::R { name, a, b, r } => format!("{name} {a} {b} {}", fmt_num(*r)),
                El::L { name, a, b, l } => format!("{name} {a} {b} {}", fmt_num(*l)),
                El::C { name, a, b, c } => format!("{name} {a} {b} {}", fmt_num(*c)),
                El::Dut { nodes } => dut_line(dut_prefix, nodes, model),
            });
        }
        out.push(self.ana.card());
        out
    }

    /// `.bsc` JSON with our part `(type, variant, params)` as DUT; `pin_order` maps the DUT node list
    /// onto the engine pin order (indices into `nodes`).
    pub fn bsc(&self, ty: &str, variant: Option<&str>, params: &BTreeMap<String, f64>, pin_order: &[usize]) -> Value {
        let mut nets: Vec<String> = vec!["0".into()];
        let pt = |n: &str, nets: &mut Vec<String>| -> [i32; 2] {
            let k = match nets.iter().position(|x| x == n) {
                Some(k) => k,
                None => {
                    nets.push(n.to_string());
                    nets.len() - 1
                }
            };
            [(k as i32) * 4, 0]
        };
        let mut parts = vec![];
        for e in &self.els {
            match e {
                El::V { name, p, n, src } => {
                    let (t, pp) = match src {
                        Src::Dc(x) | Src::Ac(x) => ("vdc", json!({ "v": x })),
                        Src::Pulse { v1, v2, td, tr, pw, per } => ("vpulse", json!({ "v1": v1, "v2": v2, "delay": td, "rise": tr, "fall": tr, "width": pw, "period": per })),
                    };
                    parts.push(json!({ "id": name, "type": t, "pins": [pt(p, &mut nets), pt(n, &mut nets)], "p": pp }));
                }
                El::I { name, p, n, dc, .. } => {
                    // ours: current leaves + into the circuit -> + is the SPICE n node
                    parts.push(json!({ "id": name, "type": "idc", "pins": [pt(n, &mut nets), pt(p, &mut nets)], "p": { "i": dc } }));
                }
                El::R { name, a, b, r } => parts.push(json!({ "id": name, "type": "res", "pins": [pt(a, &mut nets), pt(b, &mut nets)], "p": { "r": r } })),
                El::L { name, a, b, l } => parts.push(json!({ "id": name, "type": "ind", "pins": [pt(a, &mut nets), pt(b, &mut nets)], "p": { "l": l } })),
                El::C { name, a, b, c } => parts.push(json!({ "id": name, "type": "cap", "pins": [pt(a, &mut nets), pt(b, &mut nets)], "p": { "c": c } })),
                El::Dut { nodes } => {
                    let pins: Vec<[i32; 2]> = pin_order.iter().map(|&i| pt(&nodes[i], &mut nets)).collect();
                    let mut d = json!({ "id": "DUT", "type": ty, "pins": pins, "p": params });
                    if let Some(vr) = variant {
                        d["variant"] = json!(vr);
                    }
                    parts.push(d);
                }
            }
        }
        parts.push(json!({ "id": "GND", "type": "gnd", "pins": [[0, 0]] }));
        let labels: Vec<Value> = nets.iter().enumerate().skip(1).map(|(k, n)| json!({ "name": n, "at": [(k as i32) * 4, 0] })).collect();
        json!({ "bsc": 1, "name": format!("model bench {}", self.name), "parts": parts, "wires": [], "labels": labels })
    }
}

fn src_text(s: &Src) -> String {
    match s {
        Src::Dc(x) => format!("DC {}", fmt_num(*x)),
        Src::Ac(x) => format!("DC {} AC 1", fmt_num(*x)),
        Src::Pulse { v1, v2, td, tr, pw, per } => {
            format!("DC {} PULSE({} {} {} {} {} {} {})", fmt_num(*v1), fmt_num(*v1), fmt_num(*v2), fmt_num(*td), fmt_num(*tr), fmt_num(*tr), fmt_num(*pw), fmt_num(*per))
        }
    }
}

// ---------------------------------------------------------------- discrete benches

/// Device class of a catalog entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Class {
    Diode,
    Bjt { pnp: bool },
    Mos { pch: bool, vdmos: bool },
    Jfet { pch: bool },
    Opamp,
    Comparator,
    Regulator,
    Reference,
    Generic,
}

impl Class {
    pub fn of(kind: &str, mtype: &str, model_params_pchan: bool) -> Class {
        match mtype {
            "D" => Class::Diode,
            "NPN" => Class::Bjt { pnp: false },
            "PNP" | "LPNP" => Class::Bjt { pnp: true },
            "NMOS" => Class::Mos { pch: false, vdmos: false },
            "PMOS" => Class::Mos { pch: true, vdmos: false },
            "VDMOS" => Class::Mos { pch: model_params_pchan, vdmos: true },
            "NJF" => Class::Jfet { pch: false },
            "PJF" => Class::Jfet { pch: true },
            "" => match kind {
                "opamp" => Class::Opamp,
                "comparator" => Class::Comparator,
                "regulator" => Class::Regulator,
                "reference" => Class::Reference,
                _ => Class::Generic,
            },
            _ => Class::Generic,
        }
    }
    pub fn prefix(&self) -> char {
        match self {
            Class::Diode => 'D',
            Class::Bjt { .. } => 'Q',
            Class::Mos { .. } => 'M',
            Class::Jfet { .. } => 'J',
            _ => 'X',
        }
    }
    pub fn is_discrete(&self) -> bool {
        matches!(self, Class::Diode | Class::Bjt { .. } | Class::Mos { .. } | Class::Jfet { .. })
    }
    /// The class in words, for the status notes the library shows ("the NPN transistor bench"), never the Rust
    /// debug form ("Bjt { pnp: false }").
    pub fn words(&self) -> &'static str {
        match self {
            Class::Diode => "diode",
            Class::Bjt { pnp: false } => "NPN transistor",
            Class::Bjt { pnp: true } => "PNP transistor",
            Class::Mos { pch: false, vdmos: false } => "N-channel MOSFET",
            Class::Mos { pch: true, vdmos: false } => "P-channel MOSFET",
            Class::Mos { pch: false, vdmos: true } => "N-channel power MOSFET",
            Class::Mos { pch: true, vdmos: true } => "P-channel power MOSFET",
            Class::Jfet { pch: false } => "N-channel JFET",
            Class::Jfet { pch: true } => "P-channel JFET",
            Class::Opamp => "op-amp",
            Class::Comparator => "comparator",
            Class::Regulator => "regulator",
            Class::Reference => "reference",
            Class::Generic => "generic",
        }
    }
}

pub const RELTOL: f64 = 1e-6;

/// A bench whose failure does not fail the part (the diode's high-current bench, `fwdhi`).
pub const OPTIONAL_BENCH: &str = "fwdhi";

/// Benches of a discrete class. `bv`: breakdown voltage of a diode model when known.
pub fn discrete(class: Class, bv: Option<f64>) -> Vec<Bench> {
    match class {
        Class::Diode => {
            let vmax = match bv {
                Some(b) if b.is_finite() && b > 0.0 => (1.3 * b + 5.0).min(2000.0),
                _ => 100.0,
            };
            vec![
                Bench {
                    name: "fwd".into(),
                    els: vec![v("VBS", "bsa", "0", Src::Dc(0.0)), r("RBS", "bsa", "bsk", 1.0), dut(&["bsk", "0"])],
                    ana: Ana::Dc { src: "VBS".into(), start: 0.0, stop: 5.0, step: 0.02 },
                    reltol: RELTOL,
                },
                Bench {
                    name: "rev".into(),
                    els: vec![v("VBS", "bsa", "0", Src::Dc(0.0)), r("RBS", "bsa", "bsk", 100.0), dut(&["bsk", "0"])],
                    ana: Ana::Dc { src: "VBS".into(), start: 0.0, stop: -vmax, step: -vmax / 200.0 },
                    reltol: RELTOL,
                },
                // high current (V4): 0 to 5 V through 0.1 ohm, up to about 45 A, so the fit sees the series resistance
                // a power rectifier shows at its rated current (30L30CT: 0.398 V live against 0.436 V at 15 A with a fit
                // from 10 mA and 100 mA only)
                Bench {
                    name: "fwdhi".into(),
                    els: vec![v("VBS", "bsa", "0", Src::Dc(0.0)), r("RBS", "bsa", "bsk", 0.1), dut(&["bsk", "0"])],
                    ana: Ana::Dc { src: "VBS".into(), start: 0.0, stop: 5.0, step: 0.025 },
                    reltol: RELTOL,
                },
            ]
        }
        Class::Bjt { pnp } => {
            let s = if pnp { -1.0 } else { 1.0 };
            vec![
                Bench {
                    name: "gummel".into(),
                    els: vec![v("VCE", "bsc", "0", Src::Dc(2.0 * s)), v("VBE", "bsb", "0", Src::Dc(0.0)), dut(&["bsc", "bsb", "0"])],
                    ana: Ana::Dc { src: "VBE".into(), start: 0.2 * s, stop: 1.0 * s, step: 0.005 * s },
                    reltol: RELTOL,
                },
                Bench {
                    name: "out".into(),
                    els: vec![
                        v("VCE", "bsc", "0", Src::Dc(0.0)),
                        El::I { name: "IBS".into(), p: if pnp { "bsb".into() } else { "0".into() }, n: if pnp { "0".into() } else { "bsb".into() }, dc: 1e-4, ac: false },
                        dut(&["bsc", "bsb", "0"]),
                    ],
                    ana: Ana::Dc { src: "VCE".into(), start: 0.0, stop: 10.0 * s, step: 0.05 * s },
                    reltol: RELTOL,
                },
            ]
        }
        Class::Mos { pch, vdmos } => {
            let s = if pch { -1.0 } else { 1.0 };
            let (vd, vg) = if vdmos { (10.0, 10.0) } else { (5.0, 5.0) };
            let nodes: &[&str] = if vdmos { &["bsd", "bsg", "0"] } else { &["bsd", "bsg", "0", "0"] };
            vec![
                Bench {
                    name: "transfer".into(),
                    els: vec![v("VDS", "bsd", "0", Src::Dc(vd * s)), v("VGS", "bsg", "0", Src::Dc(0.0)), dut(nodes)],
                    ana: Ana::Dc { src: "VGS".into(), start: 0.0, stop: vg * s, step: 0.02 * s },
                    reltol: RELTOL,
                },
                Bench {
                    name: "output".into(),
                    els: vec![v("VDS", "bsd", "0", Src::Dc(0.0)), v("VGS", "bsg", "0", Src::Dc(vg * s)), dut(nodes)],
                    ana: Ana::Dc { src: "VDS".into(), start: 0.0, stop: vd * s, step: 0.02 * s },
                    reltol: RELTOL,
                },
            ]
        }
        Class::Jfet { pch } => {
            let s = if pch { -1.0 } else { 1.0 };
            vec![
                Bench {
                    name: "transfer".into(),
                    els: vec![v("VDS", "bsd", "0", Src::Dc(10.0 * s)), v("VGS", "bsg", "0", Src::Dc(0.0)), dut(&["bsd", "bsg", "0"])],
                    ana: Ana::Dc { src: "VGS".into(), start: -10.0 * s, stop: 0.0, step: 0.02 * s },
                    reltol: RELTOL,
                },
                Bench {
                    name: "output".into(),
                    els: vec![v("VDS", "bsd", "0", Src::Dc(0.0)), v("VGS", "bsg", "0", Src::Dc(0.0)), dut(&["bsd", "bsg", "0"])],
                    ana: Ana::Dc { src: "VDS".into(), start: 0.0, stop: 20.0 * s, step: 0.05 * s },
                    reltol: RELTOL,
                },
            ]
        }
        _ => vec![],
    }
}

/// Benches for discrete parts modelled as subcircuits (vendor power MOSFETs, Darlingtons,
/// pre-biased transistors, zener / TVS macros). Same node names and measurements as `discrete`, but
/// sized for power parts: the MOSFET transfer bench feeds the drain from 10 V through 10 Ω (Vth at
/// 250 µA is unaffected; a 3 mΩ part no longer draws kA and kW, which made the electro-thermal
/// Infineon / Vishay macros fail), and the output bench sweeps Vds to 2 V only (Rds(on) is read at
/// 0.1 V).
pub fn discrete_subckt(class: Class) -> Vec<Bench> {
    discrete_subckt_drive(class, MosDrive::STANDARD)
}

/// Gate drive of the MOSFET-subcircuit benches. The standard bench drives the gate to 10 V from a 10 V drain; parts
/// that need more (SiC: 15-20 V), parts rated for less (PDK 1.8 V cells, whose model is not valid at 10 V) and
/// depletion-mode parts (normally on, switched off by a negative gate voltage) get their own drive.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MosDrive {
    /// Gate drive magnitude (V).
    pub vg: f64,
    /// Drain supply magnitude (V), fed through 10 Ohm.
    pub vd: f64,
    /// Sweep the gate from `-0.6 vg` to `+0.4 vg`: the part is expected to be on at Vgs = 0.
    pub depletion: bool,
}

impl MosDrive {
    pub const STANDARD: MosDrive = MosDrive { vg: 10.0, vd: 10.0, depletion: false };
    /// 15 V gate drive (SiC MOSFETs rated +15 V / -4 V), drain still 10 V.
    pub const MID: MosDrive = MosDrive { vg: 15.0, vd: 10.0, depletion: false };
    /// 20 V gate drive (SiC MOSFETs: Vgs(on) 15-20 V), drain still 10 V.
    pub const HIGH: MosDrive = MosDrive { vg: 20.0, vd: 10.0, depletion: false };
    /// Low-voltage parts (8 V and 12 V P-channel load switches: body diode BV 8.2-10 V, Vgs(max) 8 V): the 10 V drain of the
    /// standard bench breaks the body diode down at Vgs = 0, so the part never looks off. 4.5 V gate, 4.5 V drain.
    pub const LOW: MosDrive = MosDrive { vg: 4.5, vd: 4.5, depletion: false };
    /// Depletion mode: Vgs from -6 V to +4 V.
    pub const DEPLETION: MosDrive = MosDrive { vg: 10.0, vd: 10.0, depletion: true };
    /// Two-terminal diode macros that break down far above the 100 V reverse sweep (bidirectional TVS diodes of 150 V to 600 V
    /// standoff, SMAJ180CA, P4SMA550CA, 5.0SMCJ120CA): the reverse sweep runs to 1 kV.
    pub const HIGH_VOLTAGE: MosDrive = MosDrive { vg: 5.0, vd: 1000.0, depletion: false };
}

/// A DC sweep of a grounded voltage source run as a slow transient ramp of that source (`ramp` seconds from `start` to `stop`) instead:
/// the DC sweep starts every point from the previous solution and can jump to another operating point of the same equations (Infineon
/// OptiMOS L1 cards: 3.9e8 A at a gate voltage just above the threshold), while the ramp carries the device's capacitances along and
/// follows the trajectory physical circuits take. Returns the bench and the node the source drives (the sweep axis of `ramp_plot`);
/// None when the bench is no DC sweep of such a source.
pub fn ramp_bench(b: &Bench, ramp: f64) -> Option<(Bench, String)> {
    let Ana::Dc { src, start, stop, .. } = &b.ana else { return None };
    let (start, stop) = (*start, *stop);
    let mut nb = b.clone();
    let mut node = None;
    for e in nb.els.iter_mut() {
        if let El::V { name, p, n, src: s } = e {
            if name.eq_ignore_ascii_case(src) && n == "0" && matches!(s, Src::Dc(_)) {
                node = Some(p.clone());
                *s = Src::Pulse { v1: start, v2: stop, td: 0.0, tr: ramp, pw: ramp * 10.0, per: ramp * 20.0 };
            }
        }
    }
    let node = node?;
    nb.ana = Ana::Tran { step: ramp / 400.0, stop: ramp };
    Some((nb, node))
}

/// The plot of a `ramp_bench` run as the plot of the DC sweep it replaces: the sweep axis is the ramped node's voltage, points where
/// it has not moved on in the sweep direction are dropped.
pub fn ramp_plot(p: &crate::ng::Plot, node: &str, dir: f64) -> Option<crate::ng::Plot> {
    let x = p.get(&format!("v({node})"))?;
    let mut keep = vec![];
    let mut last = f64::NEG_INFINITY * dir.signum();
    for (i, &xi) in x.iter().enumerate() {
        if (xi - last) * dir.signum() > 1e-9 || keep.is_empty() {
            keep.push(i);
            last = xi;
        }
    }
    let mut q = crate::ng::Plot::default();
    q.x = keep.iter().map(|&i| x[i]).collect();
    for (k, v) in &p.v {
        if v.len() == x.len() {
            q.v.insert(k.clone(), keep.iter().map(|&i| v[i]).collect());
        }
    }
    Some(q)
}

pub fn discrete_subckt_drive(class: Class, d: MosDrive) -> Vec<Bench> {
    let mut b = discrete(class, None);
    if class == Class::Diode && d.vd > 100.0 {
        for x in b.iter_mut() {
            if x.name == "rev" {
                if let Ana::Dc { stop, step, .. } = &mut x.ana {
                    *stop = -d.vd;
                    *step = -d.vd / 400.0;
                }
            }
        }
    }
    if let Class::Mos { pch, .. } = class {
        let s = if pch { -1.0 } else { 1.0 };
        for x in b.iter_mut() {
            if x.name == "transfer" {
                x.els = vec![v("VDS", "bsdd", "0", Src::Dc(d.vd * s)), r("RDS", "bsdd", "bsd", 10.0), v("VGS", "bsg", "0", Src::Dc(if d.depletion { -0.6 * d.vg * s } else { 0.0 })), dut(&["bsd", "bsg", "0"])];
                if let Ana::Dc { start, stop, step, .. } = &mut x.ana {
                    if d.depletion {
                        *start = -0.6 * d.vg * s;
                        *stop = 0.4 * d.vg * s;
                    } else {
                        *stop = d.vg * s;
                    }
                    *step = 0.02 * s * (d.vg / 10.0).max(1.0);
                }
            } else {
                if let Ana::Dc { stop, .. } = &mut x.ana {
                    *stop = 2.0 * s;
                }
                for e in x.els.iter_mut() {
                    if let El::V { name, src: Src::Dc(g), .. } = e {
                        if name == "VGS" {
                            *g = (if d.depletion { 0.4 * d.vg } else { d.vg }) * s;
                        }
                    }
                }
            }
        }
    }
    b
}

/// (drive, pin order) pairs a discrete subcircuit is benched with, in order: every gate drive with the first pin order, every
/// other pin order with the standard drive, then (MOSFETs) every other pin order with the last drive (depletion mode: BSS129 /
/// BSS135 / BSP149 list `1 = gate, 2 = source, 3 = drain` and are normally on).
pub fn mos_attempts(n_drives: usize, n_perms: usize, mos: bool) -> Vec<(usize, usize)> {
    let mut a: Vec<(usize, usize)> = (0..n_drives).map(|d| (d, 0)).collect();
    for pi in 1..n_perms {
        a.push((0, pi));
    }
    if mos && n_drives > 1 {
        for pi in 1..n_perms {
            a.push((n_drives - 1, pi));
        }
    }
    a
}

/// Gate and drain voltage a PDK transistor cell is rated for, from its name: `sky130_fd_pr__nfet_01v8` 1.8 V,
/// `..._03v3` 3.3 V, `..._g5v0d10v5` gate 5.0 V / drain 10.5 V, `..._20v0`. None for other names.
pub fn rated_drive(name: &str) -> Option<MosDrive> {
    let n = name.to_ascii_lowercase();
    if !(n.contains("nfet") || n.contains("pfet")) {
        return None;
    }
    let b = n.as_bytes();
    // `<d>[d]v<d>` starting at i: (value, end)
    let volts = |i: usize| -> Option<(f64, usize)> {
        let mut j = i;
        while j < b.len() && b[j].is_ascii_digit() && j - i < 2 {
            j += 1;
        }
        if j == i || j + 1 >= b.len() || b[j] != b'v' || !b[j + 1].is_ascii_digit() {
            return None;
        }
        let whole: f64 = n[i..j].parse().ok()?;
        Some((whole + (b[j + 1] - b'0') as f64 / 10.0, j + 2))
    };
    for i in 0..b.len() {
        if !b[i].is_ascii_digit() || (i > 0 && b[i - 1].is_ascii_digit()) {
            continue;
        }
        if let Some((vg, end)) = volts(i) {
            let mut vd = vg;
            // `g5v0d10v5`: gate rating, then `d` and the drain rating
            if i > 0 && b[i - 1] == b'g' && end < b.len() && b[end] == b'd' {
                if let Some((x, _)) = volts(end + 1) {
                    vd = x;
                }
            }
            return Some(MosDrive { vg, vd: vd.max(vg), depletion: false });
        }
    }
    None
}

/// Sanity of a discrete part from its bench measurements and plots: does it behave like the class
/// at all (a MOSFET that turns on with Vgs, a BJT with current gain, ...)? Err(why) otherwise.
pub fn discrete_sane(class: Class, m: &BTreeMap<String, f64>, plots: &[crate::ng::Plot]) -> Result<(), String> {
    discrete_sane_drive(class, m, plots, MosDrive::STANDARD)
}

/// `discrete_sane` for the gate drive the MOSFET benches ran with.
pub fn discrete_sane_drive(class: Class, m: &BTreeMap<String, f64>, plots: &[crate::ng::Plot], d: MosDrive) -> Result<(), String> {
    match class {
        Class::Mos { pch, .. } => {
            let s = if pch { -1.0 } else { 1.0 };
            let p = plots.first().ok_or("no transfer plot")?;
            let id: Vec<f64> = p.get("i(vds)").ok_or("no drain current")?.iter().map(|x| -x * s).collect();
            let imax = id.iter().cloned().fold(f64::MIN, f64::max);
            let i0 = id.first().copied().unwrap_or(0.0);
            if !imax.is_finite() || imax.abs() > 1e5 {
                return Err(format!("drain current {imax:.3e} A is not physical"));
            }
            // parts rated for a few volts only reach a fraction of an ampere into the 10 Ohm load
            let min_imax = if d.vg < 6.0 { 1e-4 } else { 1e-3 };
            if imax < min_imax {
                return Err(format!("drain current only {imax:.3e} A at |Vgs| = {} V", d.vg));
            }
            if i0.abs() > 0.01 * imax {
                return Err(if d.depletion {
                    format!("drain current {i0:.3e} A at Vgs = {} V is not off (max {imax:.3e} A)", -0.6 * d.vg)
                } else {
                    format!("drain current {i0:.3e} A at Vgs = 0 is not off (max {imax:.3e} A)")
                });
            }
            // Id rises with Vgs: no drop by more than 5 % of the maximum
            let mut peak = f64::MIN;
            for x in &id {
                if *x < peak - 0.05 * imax {
                    return Err("drain current falls while |Vgs| rises".into());
                }
                peak = peak.max(*x);
            }
            let vth = m.get("vth_250u").or(m.get("vth_10u")).copied().ok_or("no threshold crossing")?;
            let (lo, hi) = if d.depletion { (-12.0, 0.5) } else { (0.001, 12.0) };
            if !(lo..=hi).contains(&vth) {
                return Err(format!("threshold {vth:.3} V is not plausible"));
            }
            Ok(())
        }
        Class::Bjt { .. } => {
            let ic = m.get("ic_ib100u_5v").copied().unwrap_or(0.0);
            let h = m.get("hfe_1m").or(m.get("hfe_10m")).copied().unwrap_or(ic / 1e-4);
            if !h.is_finite() || h.abs() > 1e6 {
                return Err(format!("current gain {h:.3e} is not physical"));
            }
            if h < 1.5 && ic < 1.5e-4 {
                return Err(format!("no current gain (hFE {h:.3}, Ic {ic:.3e} A at Ib = 100 µA)"));
            }
            Ok(())
        }
        Class::Jfet { .. } => {
            let idss = m.get("idss").copied().unwrap_or(0.0);
            if !(1e-7..1e3).contains(&idss) {
                return Err(format!("Idss {idss:.3e} A is not plausible"));
            }
            Ok(())
        }
        Class::Diode => {
            let fwd = m.get("vf_10m").or(m.get("vf_1m")).copied();
            let rev = m.get("vbr_1m").copied();
            match (fwd, rev) {
                (Some(v), _) if (0.05..=5.0).contains(&v) => Ok(()),
                (_, Some(b)) if b > 0.0 => Ok(()),
                _ => Err(format!("no diode forward drop at 1-10 mA in 0-5 V and no reverse breakdown (vf {fwd:?})")),
            }
        }
        _ => Ok(()),
    }
}

/// ngspice's VDMOS subthreshold model (`ksubthres`) overflows exp() once (Vgs - Vto) / ksubthres passes
/// ~709 and then never finishes the operating point (AOS cards, ksubthres = 0.01, Vto = 2.5: Vgs = 10 V
/// hangs, 9 V runs). Highest safe gate drive, in 0.5 V steps, when below the bench's 10 V.
pub fn vdmos_vg_limit(vto: f64, ksubthres: f64) -> Option<f64> {
    if !(ksubthres > 0.0) || !vto.is_finite() {
        return None;
    }
    let lim = ((vto.abs() + 690.0 * ksubthres) * 2.0).floor() / 2.0;
    (lim < 10.0).then_some(lim.max(1.0))
}

/// Limit the gate drive of MOSFET benches to `vg` (transfer sweep stop, output-bench Vgs).
pub fn limit_gate(benches: &mut [Bench], vg: f64) {
    for b in benches.iter_mut() {
        for e in b.els.iter_mut() {
            if let El::V { name, src: Src::Dc(x), .. } = e {
                if name == "VGS" && x.abs() > vg {
                    *x = vg * x.signum();
                }
            }
        }
        if b.name == "transfer" {
            if let Ana::Dc { stop, .. } = &mut b.ana {
                if stop.abs() > vg {
                    *stop = vg * stop.signum();
                }
            }
        }
    }
}

/// Engine pin order for the DUT node list of a discrete class.
pub fn engine_pins(class: Class) -> Vec<usize> {
    match class {
        Class::Diode => vec![0, 1],
        Class::Bjt { .. } | Class::Jfet { .. } => vec![0, 1, 2],
        Class::Mos { .. } => vec![0, 1, 2],
        _ => vec![],
    }
}

/// Signals compared between ngspice and our engine for a bench: (ngspice name, engine name, unit).
pub fn compared(b: &Bench) -> Vec<(String, String, &'static str)> {
    let mut v = vec![];
    for e in &b.els {
        match e {
            El::V { name, .. } => v.push((format!("i({})", name.to_ascii_lowercase()), format!("I({name})"), "A")),
            El::I { n, p, .. } => {
                for node in [n, p] {
                    if node != "0" {
                        v.push((format!("v({node})"), format!("V({node})"), "V"));
                    }
                }
            }
            El::R { a, b: bb, .. } => {
                for node in [a, bb] {
                    if node != "0" && !v.iter().any(|x: &(String, String, &str)| x.0 == format!("v({node})")) {
                        v.push((format!("v({node})"), format!("V({node})"), "V"));
                    }
                }
            }
            _ => {}
        }
    }
    v
}

// ---------------------------------------------------------------- measurements

/// y at x (linear interpolation, x ascending or descending).
pub fn y_at(x: &[f64], y: &[f64], xq: f64) -> Option<f64> {
    if x.len() < 2 || x.len() != y.len() {
        return None;
    }
    for i in 1..x.len() {
        let (a, b) = (x[i - 1], x[i]);
        if (a <= xq && xq <= b) || (b <= xq && xq <= a) {
            if a == b {
                return Some(y[i]);
            }
            return Some(y[i - 1] + (y[i] - y[i - 1]) * (xq - a) / (b - a));
        }
    }
    None
}

/// First x where y crosses `yq` (linear interpolation).
pub fn x_at(x: &[f64], y: &[f64], yq: f64) -> Option<f64> {
    if x.len() < 2 || x.len() != y.len() {
        return None;
    }
    for i in 1..x.len() {
        let (a, b) = (y[i - 1], y[i]);
        if (a <= yq && yq <= b) || (b <= yq && yq <= a) {
            if a == b {
                return Some(x[i]);
            }
            return Some(x[i - 1] + (x[i] - x[i - 1]) * (yq - a) / (b - a));
        }
    }
    None
}

/// Saturation bench of a BJT (agent H, model follow-up): 10 V through 10 Ohm into the collector, the base current swept
/// 0..100 mA. Ic is then about 1 A in saturation, so the collector voltage at Ib = 100 mA is VCE(sat) at Ic ~ 1 A, Ib = Ic / 10,
/// and Ic at Ib = 10 mA shows whether the part has gain behind a built-in base-emitter network (Darlington macro models,
/// bias-resistor transistors: the 100 uA of the `out` bench is shunted away by their 10-100 Ohm resistors). It is not part of
/// `discrete()`: the validators run it on the side and ignore a failed run, so a good model never turns broken because of it.
pub fn bjt_sat(pnp: bool) -> Bench {
    let s = if pnp { -1.0 } else { 1.0 };
    Bench {
        name: "sat".into(),
        els: vec![
            v("VCS", "bsv", "0", Src::Dc(10.0 * s)),
            r("RCS", "bsv", "bsc", 10.0),
            El::I { name: "IBS".into(), p: if pnp { "bsb".into() } else { "0".into() }, n: if pnp { "0".into() } else { "bsb".into() }, dc: 0.0, ac: false },
            dut(&["bsc", "bsb", "0"]),
        ],
        ana: Ana::Dc { src: "IBS".into(), start: 0.0, stop: 0.1, step: 0.002 },
        reltol: RELTOL,
    }
}

/// Measurements of the `bjt_sat` plot: `vce_sat_1a` (|VCE| at Ib = 100 mA, Ic ~ 1 A) and `ic_ib10m` (Ic at Ib = 10 mA).
pub fn bjt_sat_measures(p: &crate::ng::Plot) -> BTreeMap<String, f64> {
    let mut m = BTreeMap::new();
    if let Some(vc) = p.get("v(bsc)") {
        let vce: Vec<f64> = vc.iter().map(|x| x.abs()).collect();
        let ic: Vec<f64> = vce.iter().map(|x| (10.0 - x) / 10.0).collect();
        put(&mut m, "vce_sat_1a", y_at(&p.x, &vce, 0.1));
        put(&mut m, "ic_ib10m", y_at(&p.x, &ic, 0.01));
    }
    m
}

/// A BJT whose own Gummel bench shows hFE >= 20 at 1 A but which cannot saturate at 1 A / 100 mA (VCE(sat) above 5 V) is broken
/// grossly (series resistance of ohms, a collector that cannot conduct); anything milder is left to the datasheet audit.
pub fn bjt_sat_sane(m: &BTreeMap<String, f64>) -> Result<(), String> {
    match (m.get("vce_sat_1a"), m.get("hfe_1")) {
        (Some(v), Some(h)) if *h >= 20.0 && *v > 5.0 => Err(format!("VCE(sat) {v:.1} V at Ic ~ 1 A, Ib = 100 mA although hFE is {h:.0} at 1 A")),
        _ => Ok(()),
    }
}

/// Gain behind a built-in base-emitter network: Ic at least 30 mA at Ib = 10 mA (hFE >= 3) while the 100 uA bench showed none.
pub fn bjt_conducts_behind_network(m: &BTreeMap<String, f64>) -> bool {
    m.get("ic_ib10m").map(|i| *i >= 0.03).unwrap_or(false)
}

/// Insert a measurement only when it is finite.
pub fn put(m: &mut BTreeMap<String, f64>, k: &str, v: Option<f64>) {
    if let Some(x) = v {
        if x.is_finite() {
            m.insert(k.to_string(), x);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diode_bench_lines_and_bsc() {
        let b = &discrete(Class::Diode, Some(5.1))[1];
        let l = b.spice_lines('D', "DZ");
        assert!(l.iter().any(|s| s == "DDUT bsk 0 DZ"), "{l:?}");
        assert!(l.last().unwrap().starts_with(".dc VBS 0 -11.63"), "{l:?}");
        let mut p = BTreeMap::new();
        p.insert("is".to_string(), 1e-14);
        let j = b.bsc("diode", Some("zener"), &p, &engine_pins(Class::Diode));
        let c = bs_engine::load(&j.to_string()).unwrap_or_else(|d| panic!("{d:?}"));
        assert!(c.nets.iter().any(|n| n.name == "bsk"));
        assert_eq!(compared(b).len(), 3);
        assert_eq!(x_at(&[0.0, 1.0, 2.0], &[0.0, 10.0, 20.0], 15.0), Some(1.5));
        assert_eq!(y_at(&[0.0, -1.0, -2.0], &[0.0, 10.0, 20.0], -1.5), Some(15.0));
    }

    #[test]
    fn bjt_sat_bench_and_verdicts() {
        let b = bjt_sat(false);
        let l = b.spice_lines('Q', "QX");
        assert!(l.iter().any(|x| x.starts_with("RCS bsv bsc")), "{l:?}");
        assert!(l.last().unwrap().starts_with(".dc IBS 0 0.1 2e-3"), "{l:?}");
        // a plot of a good power transistor: VCE 0.4 V at Ib = 100 mA, Ic = 0.96 A; gain 20 at 10 mA
        let mut p = crate::ng::Plot::default();
        p.x = vec![0.0, 0.01, 0.1];
        p.v.insert("v(bsc)".into(), vec![10.0, 9.0, 0.4]);
        let m = bjt_sat_measures(&p);
        assert!((m["vce_sat_1a"] - 0.4).abs() < 1e-9 && (m["ic_ib10m"] - 0.1).abs() < 1e-9, "{m:?}");
        let mut m2 = m.clone();
        m2.insert("hfe_1".into(), 40.0);
        assert!(bjt_sat_sane(&m2).is_ok());
        // gross: 12 V at 1 A although the Gummel bench claims hFE 40 there
        m2.insert("vce_sat_1a".into(), 12.0);
        assert!(bjt_sat_sane(&m2).is_err());
        // no hFE at 1 A: no verdict
        m2.remove("hfe_1");
        assert!(bjt_sat_sane(&m2).is_ok());
        // a Darlington macro with a 100 Ohm base-emitter resistor: gain shows at 10 mA only
        assert!(bjt_conducts_behind_network(&m));
        assert!(!bjt_conducts_behind_network(&BTreeMap::new()));
    }

    #[test]
    fn depletion_drive_is_tried_with_every_pin_order() {
        let a = mos_attempts(5, 3, true);
        assert_eq!(a.len(), 5 + 2 + 2);
        assert!(a.contains(&(4, 2)) && a.contains(&(0, 1)) && a[0] == (0, 0));
        // a BJT has one drive: no extra attempts
        assert_eq!(mos_attempts(1, 6, false).len(), 6);
    }

    #[test]
    fn low_voltage_drive_keeps_a_8v_part_below_its_body_diode_breakdown() {
        // P-channel 8 V part: drain at -4.5 V (not -10 V, past the diode's BV of 8.2 V), gate swept to -4.5 V
        let b = discrete_subckt_drive(Class::Mos { pch: true, vdmos: false }, MosDrive::LOW);
        let t = b.iter().find(|x| x.name == "transfer").unwrap();
        let l = t.spice_lines('X', "XSI");
        assert!(l.iter().any(|s| s.starts_with("VDS bsdd 0") && s.contains("-4.5")), "{l:?}");
        assert!(l.last().unwrap().starts_with(".dc VGS 0 -4.5"), "{l:?}");
        // the drive passes the drain-current check with a few hundred mA into the 10 Ohm load
        assert_eq!(MosDrive::LOW.vd, 4.5);
        assert!(MosDrive::LOW.vg < 6.0);
    }

    #[test]
    fn dc_sweep_becomes_a_ramp_of_the_swept_source() {
        let b = &discrete_subckt(Class::Mos { pch: false, vdmos: true })[0];
        let (r, node) = ramp_bench(b, 1e-4).expect("transfer is a sweep of VGS");
        assert_eq!(node, "bsg");
        let l = r.spice_lines('X', "M1");
        assert!(l.iter().any(|s| s.starts_with("VGS bsg 0 DC 0 PULSE(0 10 0 1e-4 1e-4 1e-3 2e-3)")), "{l:?}");
        assert!(l.last().unwrap().starts_with(".tran 2.5e-7 1e-4"), "{l:?}");
        // an AC bench is no sweep
        assert!(ramp_bench(&Bench { name: "ac".into(), els: vec![], ana: Ana::Ac { f1: 1.0, f2: 10.0, ppd: 1 }, reltol: 1e-4 }, 1e-4).is_none());
    }

    #[test]
    fn ramp_plot_is_a_sweep_plot_in_the_sweep_direction() {
        let mut p = crate::ng::Plot::default();
        p.x = vec![0.0, 1.0, 2.0, 3.0, 4.0];
        p.v.insert("v(bsg)".into(), vec![0.0, 0.0, 1.0, 2.0, 2.0]);
        p.v.insert("i(vds)".into(), vec![-1.0, -1.1, -2.0, -3.0, -3.1]);
        let q = ramp_plot(&p, "bsg", 1.0).unwrap();
        assert_eq!(q.x, vec![0.0, 1.0, 2.0]);
        assert_eq!(q.get("i(vds)").unwrap(), &vec![-1.0, -2.0, -3.0]);
        // a negative sweep (P-channel)
        p.v.insert("v(bsg)".into(), vec![0.0, 0.0, -1.0, -2.0, -2.0]);
        assert_eq!(ramp_plot(&p, "bsg", -1.0).unwrap().x, vec![0.0, -1.0, -2.0]);
    }

    #[test]
    fn relax_level_2_has_no_cshunt_and_level_5_adds_it() {
        // the LT op-amp macros whose swing sweep converges only at level 2 failed or hung once level 2 carried cshunt
        let b = Bench { name: "t".into(), els: vec![], ana: Ana::Dc { src: "V1".into(), start: -5.5, stop: 5.5, step: 0.11 }, reltol: 1e-4 };
        let (_, o2, rev2, _) = relaxed(&b, 2).unwrap();
        assert!(rev2 && !o2.contains("cshunt"), "{o2}");
        let (b5, o5, rev5, _) = relaxed(&b, 5).unwrap();
        assert!(rev5 && o5.starts_with(&o2) && o5.contains("cshunt=1e-15"), "{o5}");
        assert!(matches!(b5.ana, Ana::Dc { start, stop, .. } if start == 5.5 && stop == -5.5));
        assert_eq!(RELAX_LADDER, [0, 1, 2, 5]);
    }
}
