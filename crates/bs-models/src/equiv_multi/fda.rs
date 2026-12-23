//! Fully differential amplifiers (`fda`): two inputs, two outputs and an output common-mode pin.
//!
//! The part is read in its usual circuit, 1 kohm in and 1 kohm of feedback from each output to the opposite input, or
//! driven straight when it holds its gain resistors itself. The loop gain comes from the closed-loop response. The live
//! record is a composite of engine parts: one op-amp for the difference gain (gain, crossover, phase margin, slew),
//! two sources that put half of it on each side of the common-mode voltage, and an op-amp behind each output for its
//! rails and output current.
//!
//! Limits: gain 1 %, common-mode response 1 %, loop crossover 10 %, phase margin 10 degrees, bandwidth 15 %, slew 15 %, output
//! swing 5 % of the supply, supply current 20 %, output offset and common-mode offset 10 mV. The bandwidth of the
//! common-mode pin is not modelled.

use crate::bench::{Ana, Bench, El, Src};
use crate::equiv::{EquivJob, EquivOut};
use crate::ic;
use crate::ng::{NgFail, Plot};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::Duration;

use super::family::Family;
use super::gainamp::{at_center, edge_slew, line, sig6, Dut};
use super::opamp::{fmt_si, sig, worst_key};
use super::{HowText, PinRig};

pub struct FdaFamily;

/// Gain and feedback resistors of the bench (ohm), and the load of each output.
const RG: f64 = 1e3;
const RL: f64 = 10e3;
/// Output of each side over the difference op-amp's output: the op-amp stays clear of its own rails.
const K: f64 = 2.0;

impl Family for FdaFamily {
    fn name(&self) -> &'static str {
        "fda"
    }

    fn applies(&self, job: &EquivJob, pins: &[String]) -> bool {
        (job.kind == "opamp" || job.mode == "opamp") && !ic::fda_pin_roles_at(&job.mpn, pins, &job.path, job.line).is_empty()
    }

    fn fit(&self, job: &EquivJob, rig: &mut PinRig, pins: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
        let saved = rig.timeout;
        rig.timeout = saved.min(Duration::from_secs(20));
        let r = fit(job, rig, pins, why);
        rig.timeout = saved;
        match r {
            Err(e) if e.fatal || e.kind == "timeout" => {
                *why = Some(format!("fda-bench: {}", e.message.chars().take(140).collect::<String>()));
                Ok(None)
            }
            other => other,
        }
    }

    fn yields_to_network(&self) -> bool {
        true
    }
}

#[derive(Clone, Debug)]
struct Amp {
    roles: Vec<&'static str>,
    vp: f64,
    vn: f64,
    /// The part holds its gain resistors: the inputs are driven straight.
    inside: bool,
}

struct Drive {
    p: Src,
    n: f64,
    ocm: f64,
    rl: f64,
}

impl Amp {
    fn mid(&self) -> f64 {
        0.5 * (self.vp + self.vn)
    }
    fn pin(&self, r: &str) -> Option<usize> {
        self.roles.iter().position(|x| *x == r)
    }
    fn drive(&self) -> Drive {
        Drive { p: Src::Dc(self.mid()), n: self.mid(), ocm: self.mid(), rl: RL }
    }
    fn bench(&self, name: &str, d: &Drive, ana: Ana) -> Bench {
        let v = |name: &str, p: &str, src: Src| El::V { name: name.into(), p: p.into(), n: "0".into(), src };
        let res = |name: &str, a: &str, b: &str, r: f64| El::R { name: name.into(), a: a.into(), b: b.into(), r };
        let mut els = vec![v("VP", "bsvp", Src::Dc(self.vp)), v("VCM", "bscm", Src::Dc(d.ocm)), v("VMID", "bsmid", Src::Dc(self.mid())), v("VIN", "bsin", d.p.clone()), v("VIN2", "bsin2", Src::Dc(d.n))];
        if self.vn != 0.0 {
            els.push(v("VN", "bsvn", Src::Dc(self.vn)));
        }
        let (mut ip, mut im) = ("bsin", "bsin2");
        if !self.inside {
            els.extend([res("RG1", "bsin", "bsinp", RG), res("RG2", "bsin2", "bsinn", RG), res("RF1", "bsoutn", "bsinp", RG), res("RF2", "bsout", "bsinn", RG)]);
            (ip, im) = ("bsinp", "bsinn");
        }
        els.extend([res("RL1", "bsout", "bsmid", d.rl), res("RL2", "bsoutn", "bsmid", d.rl)]);
        let mut nodes = vec![];
        for (i, r) in self.roles.iter().enumerate() {
            nodes.push(match *r {
                "inp" => ip.to_string(),
                "inn" => im.into(),
                "out" => "bsout".into(),
                "outn" => "bsoutn".into(),
                "vocm" => "bscm".into(),
                "vp" | "en" => "bsvp".into(),
                "vn" if self.vn == 0.0 => "0".into(),
                "vn" => "bsvn".into(),
                "gnd" => "0".into(),
                _ => {
                    let n = format!("bsx{i}");
                    els.push(res(&format!("RX{i}"), &n, "0", 1e8));
                    n
                }
            });
        }
        els.push(El::Dut { nodes });
        Bench { name: name.into(), els, ana, reltol: 1e-3 }
    }
}

/// The figures of the part on its bench.
#[derive(Clone, Debug, Default)]
struct Read {
    /// difference gain, offset of the difference, common mode of the outputs against the pin
    g: f64,
    off: f64,
    ocm: f64,
    /// response of the output common mode to the pin, conductance of the pin (S) and the voltage it floats at
    kcm: f64,
    ycm: f64,
    /// conductance at the driven input (S), for a part with its own resistors
    yin: f64,
    iq: Option<f64>,
    fc: Option<f64>,
    pm: Option<f64>,
    f3: Option<f64>,
    slew: Option<f64>,
    hi: Option<f64>,
    lo: Option<f64>,
    isc: Option<f64>,
}

fn diff(p: &Plot) -> Option<Vec<f64>> {
    let (a, b) = (p.get("v(bsout)")?, p.get("v(bsoutn)")?);
    (a.len() == b.len() && a.len() == p.x.len()).then(|| a.iter().zip(b).map(|(x, y)| x - y).collect())
}

/// Bandwidth of the difference, and the loop's crossover and phase margin: with a closed-loop response `h` relative to the ideal
/// gain the loop gain is `h / (1 - h)`.
fn loop_of(p: &Plot, g: f64) -> (Option<f64>, Option<f64>, Option<f64>) {
    let (Some(a), Some(b)) = (p.cget("v(bsout)"), p.cget("v(bsoutn)")) else { return (None, None, None) };
    let h: Vec<(f64, f64)> = a.iter().zip(b).map(|(x, y)| ((x.0 - y.0) / g, (x.1 - y.1) / g)).collect();
    let m: Vec<f64> = h.iter().map(|z| z.0.hypot(z.1)).collect();
    let at = |i: usize, t: f64| p.x[i - 1] * (p.x[i] / p.x[i - 1]).powf(t);
    let lim = m[0] * std::f64::consts::FRAC_1_SQRT_2;
    let f3 = m.iter().position(|x| *x < lim).filter(|i| *i > 0).map(|i| at(i, (m[i - 1] / lim).ln() / (m[i - 1] / m[i]).ln()));
    // |h / (1 - h)| = 1 where Re h = 1/2
    let c = h.iter().position(|z| z.0 < 0.5).filter(|i| *i > 0);
    let (mut fc, mut pm) = (None, None);
    if let Some(i) = c {
        let t = (h[i - 1].0 - 0.5) / (h[i - 1].0 - h[i].0);
        let y = h[i - 1].1 + t * (h[i].1 - h[i - 1].1);
        // h = 1/2 + j y: h / (1 - h) has the angle 2 atan(2 y)
        fc = Some(at(i, t));
        pm = Some(180.0 + 2.0 * (2.0 * y).atan().to_degrees());
    }
    (f3, fc, pm)
}

fn read(dut: &mut Dut, a: &Amp, like: Option<&Read>) -> Result<Option<Read>, NgFail> {
    let mid = a.mid();
    let vs = a.vp - a.vn;
    let mut r = Read::default();
    let dv = 0.02 * vs;
    let sweep = |s: &str, dv: f64| Ana::Dc { src: s.into(), start: mid - dv, stop: mid + dv, step: dv / 4.0 };
    let Some(p) = dut.run(&a.bench("fda", &a.drive(), sweep("VIN", dv)))? else { return Ok(None) };
    let Some((g, off)) = diff(&p).and_then(|d| line(&p.x, &d)) else { return Ok(None) };
    let side = |k: &str| p.get(k).and_then(|v| line(&p.x, v)).map(|l| l.0);
    let (Some(sa), Some(sb)) = (side("v(bsout)"), side("v(bsoutn)")) else { return Ok(None) };
    if g <= 0.05 || sa * sb >= 0.0 || (sa + sb).abs() > 0.3 * g {
        return Ok(None);
    }
    (r.g, r.off) = (g, off);
    r.ocm = 0.5 * (at_center(&p, "v(bsout)").unwrap_or(0.0) + at_center(&p, "v(bsoutn)").unwrap_or(0.0)) - mid;
    r.iq = at_center(&p, "i(vp)").map(f64::abs);
    r.yin = p.get("i(vin)").and_then(|i| line(&p.x, i)).map_or(0.0, |l| -l.0);
    if let Some(p) = dut.run(&a.bench("ocm", &a.drive(), sweep("VCM", dv)))? {
        let c: Option<Vec<f64>> = p.get("v(bsout)").zip(p.get("v(bsoutn)")).map(|(x, y)| x.iter().zip(y).map(|(x, y)| 0.5 * (x + y)).collect());
        r.kcm = c.and_then(|c| line(&p.x, &c)).map_or(0.0, |l| l.0);
        r.ycm = p.get("i(vcm)").and_then(|i| line(&p.x, i)).map_or(0.0, |l| -l.0);
    }
    let mut d = a.drive();
    d.p = Src::Ac(mid);
    if let Some(p) = dut.run(&a.bench("ac", &d, Ana::Ac { f1: 10.0, f2: 3e10, ppd: 40 }))? {
        (r.f3, r.fc, r.pm) = loop_of(&p, g);
    }
    // each output to its rails: the inputs apart by the supply over the gain, one each way
    let far = |dut: &mut Dut, rl: f64| -> Result<Option<(f64, f64)>, NgFail> {
        let mut d = a.drive();
        let x = (1.2 * vs / g).min(0.5 * vs);
        d.n = mid - x;
        d.rl = rl;
        let b = a.bench("swing", &d, Ana::Dc { src: "VIN".into(), start: mid - x, stop: mid + x, step: x / 20.0 });
        Ok(dut.run(&b)?.and_then(|p| Some((*p.get("v(bsout)")?.last()?, *p.get("v(bsoutn)")?.last()?))))
    };
    if let Some((h, l)) = far(dut, RL)?.filter(|_| g > 0.7) {
        (r.hi, r.lo) = (Some(h), Some(l));
        r.isc = far(dut, 1.0)?.map(|x| x.0 - mid).filter(|v| *v > 1e-4);
    }
    let f3 = like.and_then(|l| l.f3).or(r.f3).unwrap_or(1e6);
    let h = 0.25 * vs / g;
    let mut t = 6.0 / f3;
    for _ in 0..4 {
        if let Some(s) = like.and_then(|l| l.slew) {
            t = t.max(5.0 * h * g / s);
        }
        let mut d = a.drive();
        d.p = Src::Pulse { v1: mid - h, v2: mid + h, td: 0.05 * t, tr: 1e-3 * t, pw: 10.0 * t, per: 40.0 * t };
        let Some(p) = dut.run(&a.bench("slew", &d, Ana::Tran { step: t / 400.0, stop: 1.05 * t }))? else { break };
        let Some(y) = diff(&p) else { break };
        if y[y.len() - 1] - y[0] > 1.8 * h * g || like.is_some() {
            r.slew = edge_slew(&p.x, &y);
            break;
        }
        t *= 6.0;
    }
    Ok(Some(r))
}

#[derive(Clone, Debug)]
struct Knobs {
    gbw: f64,
    pm: f64,
    slew: f64,
    hi: f64,
    lo: f64,
    /// second pole and right-half-plane zero of the loop (Hz) in place of the pole of `pm`
    pz: Option<(f64, f64)>,
}

/// Loop `a / jf (1 - jf / z) / (1 + jf / p)` with the crossover `fc`, the phase margin `pm` (degrees) and the closed-loop bandwidth `f3`:
/// (a, p, z). A pole alone takes gain with the phase and leaves the THS4531A 34 MHz of its 51.
fn loop_with(fc: f64, pm: f64, f3: f64) -> (f64, f64, f64) {
    let th = (90.0 - pm).clamp(0.5, 89.0).to_radians();
    let low = fc / th.tan();
    let at = |k: usize| {
        let p = low * 1e3f64.powf(k as f64 / 300.0);
        let z = fc / (th - (fc / p).atan()).max(1e-9).tan();
        (fc * (1.0 + (fc / p).powi(2)).sqrt() / (1.0 + (fc / z).powi(2)).sqrt(), p, z)
    };
    // closed loop 1 / (1 + 1 / L), 1 / L = jf (1 + jf / p) / (a (1 - jf / z))
    let width = |(a, p, z): (f64, f64, f64)| {
        (0..500).map(|i| 0.05 * fc * 1.02f64.powi(i)).find(|f| {
            let (nr, ni) = (-f * f / p, *f);
            let d = a * (1.0 + (f / z).powi(2));
            let (x, y) = ((nr - ni * f / z) / d, (ni + nr * f / z) / d);
            (1.0 + x).powi(2) + y * y > 2.0
        })
    };
    let off = |k: &usize| width(at(*k)).map_or(f64::INFINITY, |w| (w / f3).ln().abs());
    at((0..=300).min_by(|a, b| off(a).total_cmp(&off(b))).unwrap_or(0))
}

/// Headroom of a part whose gain is too low to drive its outputs to the rails: with none at all the live engine finds no operating point
/// (LTC6363-.5).
fn unread(a: &Amp) -> f64 {
    0.01 * (a.vp - a.vn)
}

fn record(a: &Amp, m: &Read, k: &Knobs) -> Option<Value> {
    let n = a.roles.len();
    let (ip, im, op, on, cm, vp, vn) = (a.pin("inp")?, a.pin("inn")?, a.pin("out")?, a.pin("outn")?, a.pin("vocm")?, a.pin("vp")?, a.pin("vn")?);
    let (d, half, p, q) = (n, n + 1, n + 2, n + 3);
    let inner = if a.inside { 6 } else { 4 };
    let gnd = n + inner;
    let (mut a1, mut a2) = (ip, im);
    let mut units = vec![];
    if a.inside {
        (a1, a2) = (n + 4, n + 5);
        let rg = (1.0 - m.g / (2.0 * (1.0 + m.g))) / m.yin.max(1e-9);
        for (x, y, r) in [(ip, a1, rg), (on, a1, rg * m.g), (im, a2, rg), (op, a2, rg * m.g)] {
            units.push(json!({ "type": "res", "p": { "r": sig6(r) }, "pins": [x, y] }));
        }
    }
    // input offset that gives the measured offset of the difference
    let vos = m.off / (1.0 + m.g);
    // two loops, one inside the other: more gain, or faster output stages, and the live engine misses operating points (THS4531A)
    let mut core = json!({ "gain": 1e4, "gbw": sig(k.gbw), "slew": sig(k.slew), "pm": sig(k.pm), "rout": 1.0, "vos": sig(vos) });
    if let Some((p, z)) = k.pz {
        core["fp2"] = json!(sig(p));
        core["fz2"] = json!(sig(-z));
    }
    if let Some(i) = m.iq {
        core["iq"] = json!(sig(i));
    }
    units.push(json!({ "type": "opamp", "variant": "5pin", "p": core, "pins": [a1, a2, d, vp, vn] }));
    for x in [vp, vn] {
        units.push(json!({ "type": "res", "p": { "r": 1e7 }, "pins": [x, half] }));
    }
    let fast = k.gbw.max(1e6) * 100.0;
    for (node, out, s) in [(p, op, K), (q, on, -K)] {
        units.push(json!({ "type": "vcvs", "variant": "poly2", "p": { "poly": [sig6(m.ocm), sig6(m.kcm), s] }, "pins": [node, gnd, cm, gnd, d, half] }));
        let mut o = json!({ "gain": 1e4, "gbw": sig(fast), "slew": sig(k.slew * 1e3), "rail_hi": sig(k.hi), "rail_lo": sig(k.lo), "rout": 10.0, "iq": 0 });
        if let Some(i) = m.isc {
            o["isc"] = json!(sig(i));
        }
        units.push(json!({ "type": "opamp", "variant": "5pin", "p": o, "pins": [node, out, out, vp, vn] }));
    }
    for (k, r) in a.roles.iter().enumerate() {
        if let Some(o) = [("fbp", op), ("fbn", on)].iter().find(|x| x.0 == *r) {
            units.push(json!({ "type": "res", "p": { "r": 0.1 }, "pins": [k, o.1] }));
        }
    }
    if m.ycm > 1e-9 {
        units.push(json!({ "type": "res", "p": { "r": sig6(1.0 / m.ycm) }, "pins": [cm, half] }));
    }
    Some(json!({ "type": "multi", "nodes": inner, "p": {}, "units": units }))
}

fn norms(a: &Amp, o: &Read, m: &Read) -> BTreeMap<String, f64> {
    let mut e = BTreeMap::new();
    let vs = a.vp - a.vn;
    let mut put = |k: &str, x: f64| {
        e.insert(k.to_string(), if x.is_finite() { x } else { 99.0 });
    };
    put("gain", (o.g / m.g - 1.0).abs() / 0.01);
    put("offset", (o.off - m.off).abs() / 10e-3);
    put("common-mode offset", (o.ocm - m.ocm).abs() / 10e-3);
    put("common-mode response", (o.kcm - m.kcm).abs() / 0.01);
    let mut opt = |k: &str, a: Option<f64>, b: Option<f64>, f: &dyn Fn(f64, f64) -> f64| {
        if let Some(b) = b {
            put(k, a.map_or(99.0, |a| f(a, b)));
        }
    };
    let rel = |l: f64| move |a: f64, b: f64| (a - b).abs() / b.abs().max(1e-30) / l;
    opt("loop crossover", o.fc, m.fc, &rel(0.10));
    opt("phase margin", o.pm, m.pm, &|a, b| (a - b).abs() / 10.0);
    opt("bandwidth", o.f3, m.f3, &rel(0.15));
    opt("slew", o.slew, m.slew, &rel(0.15));
    opt("high level", o.hi, m.hi, &|a, b| (a - b).abs() / (0.05 * vs));
    opt("low level", o.lo, m.lo, &|a, b| (a - b).abs() / (0.05 * vs));
    opt("supply current", o.iq, m.iq, &|a, b| (a - b).abs() / (0.2 * b).max(1e-6));
    e
}

/// Pins without a role that are an output's own feedback terminal (LMH6554 `fbp`, `fbm`): their voltage is that output's.
fn feedback_pins(a: &mut Amp, rig: &mut PinRig) -> Result<(), NgFail> {
    let mut d = a.drive();
    d.p = Src::Dc(a.mid() + 0.05 * (a.vp - a.vn));
    let Ok(p) = super::opamp::run_bench(rig, &a.bench("fda", &d, Ana::Dc { src: "VIN".into(), start: a.mid(), stop: a.mid() + 0.05 * (a.vp - a.vn), step: 0.025 * (a.vp - a.vn) })) else { return Ok(()) };
    let same = |x: &str, y: &str| p.get(x).zip(p.get(y)).is_some_and(|(x, y)| x.len() == y.len() && x[0] != x[x.len() - 1] && x.iter().zip(y).all(|(a, b)| (a - b).abs() < 1e-3));
    for i in 0..a.roles.len() {
        if a.roles[i] == "x" {
            let node = format!("v(bsx{i})");
            a.roles[i] = if same(&node, "v(bsout)") { "fbp" } else if same(&node, "v(bsoutn)") { "fbn" } else { "x" };
        }
    }
    Ok(())
}

type Fit = (f64, BTreeMap<String, f64>, Value);

/// The record whose figures come closest to the vendor's: score, error of each figure over its limit, record.
fn adjusted(a: &Amp, m: &Read, mpn: &str) -> Result<Option<Fit>, NgFail> {
    let (fc, pm) = (m.fc.unwrap_or(1e6), m.pm.unwrap_or(60.0));
    // loop gain = 2 K A / (1 + g): the op-amp's product for the crossover read
    let mut k = Knobs {
        gbw: fc * (1.0 + m.g) / (2.0 * K),
        pm: pm.clamp(1.0, 90.0),
        slew: m.slew.unwrap_or(fc * 6.0 * (a.vp - a.vn)) / (2.0 * K),
        hi: m.hi.map_or(unread(a), |v| (a.vp - v).max(0.0)),
        lo: m.lo.map_or(unread(a), |v| (v - a.vn).max(0.0)),
        pz: None,
    };
    let mut best: Option<Fit> = None;
    // crossover, phase margin and bandwidth asked of the loop, moved by what the record reads
    let mut aim = m.f3.map(|f3| (fc, pm, f3));
    for poles in [false, true] {
        if best.as_ref().is_some_and(|b| b.1.values().all(|x| *x < 1.0)) {
            break;
        }
        for _ in 0..if poles { 9 } else { 6 } {
            if let Some((fc, pm, f3)) = aim.filter(|_| poles) {
                let (a, p, z) = loop_with(fc, pm, f3);
                k.gbw = a * (1.0 + m.g) / (2.0 * K);
                k.pz = Some((p, z));
            }
            let Some(eq) = record(a, m, &k) else { break };
            let Some(o) = read(&mut Dut::Record(&eq), a, Some(m))? else { break };
            let e = norms(a, &o, m);
            let score: f64 = e.values().map(|x| x * x).sum();
            ic::opamp_debug(&format!("fda {}: {k:?} score {score:.3} {e:?}", mpn));
            if best.as_ref().map_or(true, |b| score < b.0) {
                best = Some((score, e.clone(), eq));
            }
            if e.values().all(|x| *x < 0.2) {
                break;
            }
            if poles {
                if let (Some(a), Some(x), Some(p), Some(w)) = (&mut aim, o.fc, o.pm, o.f3) {
                    *a = (a.0 * (fc / x).clamp(0.5, 2.0), a.1 + 0.8 * (pm - p), a.2 * (m.f3.unwrap_or(w) / w).clamp(0.5, 2.0));
                }
            }
            if let (Some(x), Some(y), false) = (o.fc, m.fc, poles) {
                k.gbw *= (y / x).clamp(0.3, 3.0);
            }
            if let (Some(x), Some(y), false) = (o.pm, m.pm, poles) {
                k.pm = (k.pm + 0.8 * (y - x)).clamp(1.0, 90.0);
            }
            if let (Some(x), Some(y)) = (o.slew, m.slew) {
                k.slew *= (y / x).clamp(0.3, 3.0);
            }
            if let (Some(x), Some(y)) = (o.hi, m.hi) {
                k.hi = (k.hi + x - y).max(0.0);
            }
            if let (Some(x), Some(y)) = (o.lo, m.lo) {
                k.lo = (k.lo + y - x).max(0.0);
            }
        }
    }
    Ok(best)
}

fn fit(job: &EquivJob, rig: &mut PinRig, pins: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
    let mut found: Option<(Amp, Read)> = None;
    'find: for (vp, vn) in [(5.0, -5.0), (2.5, -2.5), (5.0, 0.0), (1.65, -1.65), (3.3, 0.0)] {
        for roles in ic::fda_pin_roles_at(&job.mpn, pins, &job.path, job.line) {
            for inside in [false, true] {
                let a = Amp { roles: roles.clone(), vp, vn, inside };
                let Some(m) = read(&mut Dut::Vendor(rig), &a, None)? else { continue };
                ic::opamp_debug(&format!("fda {}: {a:?} {m:?}", job.mpn));
                // the outside resistors set a gain of 1; a part that holds its own resistors reads less there
                if m.fc.is_none() || m.f3.is_none() || (m.kcm - 1.0).abs() > 0.05 || (!inside && !(0.95..1.05).contains(&m.g)) || (inside && (m.g > 100.0 || m.yin < 1e-6)) {
                    continue;
                }
                found = Some((a, m));
                break 'find;
            }
        }
    }
    let Some((mut a, m)) = found else {
        *why = Some("fda-pins: the outputs do not follow the inputs with 1 kohm resistors on any supply; no differential stand-in".into());
        return Ok(None);
    };
    feedback_pins(&mut a, rig)?;
    let (fc, pm) = (m.fc.unwrap_or(1e6), m.pm.unwrap_or(60.0));
    let best = adjusted(&a, &m, &job.mpn)?;
    let Some((_, e, eq)) = best else {
        *why = Some("fda-live: the live engine does not run the record".into());
        return Ok(None);
    };
    let (key, worst) = worst_key(&e);
    let mut t = HowText::new("Measured on the vendor model");
    if a.inside {
        t.figure(format!("gain {:.4} V/V", m.g));
    }
    t.figure(format!("loop crossover {}", fmt_si(fc, "Hz")));
    t.figure(format!("phase margin {pm:.0} deg"));
    if let Some(s) = m.slew {
        t.figure(format!("slew {}", fmt_si(s, "V/s")));
    }
    if let Some(i) = m.iq {
        t.figure(format!("supply current {}", fmt_si(i, "A")));
    }
    let detail = format!("fully differential amplifier on {}/{} V, pins {:?}: {}; worst error {:.0} % of the limit ({key})", a.vp, a.vn, a.roles, e.iter().map(|(k, v)| format!("{k} {:.0} %", v * 100.0)).collect::<Vec<_>>().join(", "), worst * 100.0);
    Ok(Some(EquivOut {
        id: job.id.clone(),
        mpn: job.mpn.clone(),
        kind: job.kind.clone(),
        status: "fit".into(),
        family: "fda".into(),
        equiv: Some(eq),
        err: sig(worst),
        max: sig(worst),
        limit: 1.0,
        over_limit: worst > 1.0,
        how: t.how(),
        detail,
        ..Default::default()
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn amp(inside: bool) -> Amp {
        Amp { roles: vec!["inp", "inn", "vocm", "vp", "vn", "out", "outn"], vp: 5.0, vn: -5.0, inside }
    }

    #[test]
    fn both_outputs_carry_half_the_difference_around_the_common_mode_pin() {
        let m = Read { g: 1.0, kcm: 1.0, ocm: 2e-3, hi: Some(4.0), lo: Some(-3.9), isc: Some(50e-3), iq: Some(5e-3), slew: Some(100e6), ..Default::default() };
        let k = Knobs { gbw: 20e6 * 2.0 / 4.0, pm: 60.0, slew: 25e6, hi: 1.0, lo: 1.1, pz: None };
        let eq = record(&amp(false), &m, &k).unwrap();
        let o = read(&mut Dut::Record(&eq), &amp(false), Some(&m)).unwrap().unwrap_or_else(|| panic!("does not run: {eq}"));
        assert!((o.g - 1.0).abs() < 1e-3 && (o.kcm - 1.0).abs() < 1e-3 && (o.ocm - 2e-3).abs() < 1e-3, "{o:?}");
        // a 20 MHz loop with its pole at 10 MHz / tan 30 deg = 17.3 MHz crosses at 15 MHz, 49 deg from 180
        assert!((o.fc.unwrap() / 15e6 - 1.0).abs() < 0.05 && (o.pm.unwrap() - 49.0).abs() < 2.0, "{o:?}");
        assert!((o.hi.unwrap() - 4.0).abs() < 0.1 && (o.lo.unwrap() + 3.9).abs() < 0.1, "{o:?}");
    }

    #[test]
    fn a_part_with_its_own_resistors_keeps_its_gain_and_input_resistance() {
        // gain 2 with 500 ohm in: the driven input sees Rg / (1 - g / (2 (1 + g)))
        let yin = (1.0 - 2.0 / 6.0) / 500.0;
        let m = Read { g: 2.0, kcm: 1.0, yin, ..Default::default() };
        let k = Knobs { gbw: 50e6, pm: 70.0, slew: 100e6, hi: 0.0, lo: 0.0, pz: None };
        let eq = record(&amp(true), &m, &k).unwrap();
        let o = read(&mut Dut::Record(&eq), &amp(true), Some(&m)).unwrap().unwrap_or_else(|| panic!("does not run: {eq}"));
        assert!((o.g - 2.0).abs() < 2e-3 && (o.yin / yin - 1.0).abs() < 0.01, "{o:?}");
    }

    #[test]
    fn a_gain_of_a_half_has_an_operating_point_and_a_bandwidth() {
        // LTC6363-.5: no swing is read, the bandwidth of the record was not either
        let a = Amp { roles: vec!["inn", "vocm", "vp", "out", "outn", "vn", "en", "inp"], vp: 5.0, vn: -5.0, inside: true };
        let m = Read { g: 0.5, kcm: 0.999991, ycm: 5.5756e-7, yin: 5.95235e-4, iq: Some(1.8617e-3), fc: Some(20.538e6), pm: Some(56.57), f3: Some(34.49e6), slew: Some(43.9e6), ..Default::default() };
        let k = Knobs { gbw: 7.7e6, pm: 56.57, slew: 11.08e6, hi: unread(&a), lo: unread(&a), pz: None };
        let o = read(&mut Dut::Record(&record(&a, &m, &k).unwrap()), &a, Some(&m)).unwrap().unwrap();
        assert!((o.g - 0.5).abs() < 1e-3 && o.fc.is_some() && o.f3.is_some(), "{o:?}");
        // THS4531A: the bandwidth was missing at every other step of its fit
        let a = Amp { roles: vec!["outn", "out", "vocm", "inn", "inp", "vn", "vp", "en"], inside: false, ..a };
        let m = Read { g: 1.0, off: 1.96e-4, ocm: 3e-3, kcm: 1.012, ycm: 1.54e-5, yin: 7.5e-4, iq: Some(2.54e-4), fc: Some(18.99e6), pm: Some(54.46), f3: Some(51.05e6), slew: Some(2.76e8), hi: Some(4.803), lo: Some(-4.913), isc: Some(0.0435) };
        for (gbw, pm, slew, hi, lo) in [(9.4958e6, 54.46, 6.9005e7, 0.19684, 0.08709), (9.4958e6, 54.46, 9.7403e7, 0.13746, 0.02714), (1.22656e7, 65.17, 1.07776e8, 0.14084, 0.03044)] {
            let o = read(&mut Dut::Record(&record(&a, &m, &Knobs { gbw, pm, slew, hi, lo, pz: None }).unwrap()), &a, Some(&m)).unwrap().unwrap();
            assert!(o.fc.is_some() && o.f3.is_some() && (o.g - 1.0).abs() < 1e-3, "{gbw}: {o:?}");
        }
        let (a1, p1, z1) = loop_with(19e6, 54.0, 51e6);
        assert!(a1 > 10e6 && p1 > 26e6 && z1 > 26e6, "{a1} {p1} {z1}");
        // 51 MHz of bandwidth over a crossover at 19 MHz with 54 degrees: a second pole alone gives 34 MHz
        let (_, e, _) = adjusted(&a, &m, "THS4531A").unwrap().unwrap();
        assert!(e.values().all(|x| *x < 1.0), "{e:?}");
    }

    #[test]
    fn the_loop_gain_comes_from_the_closed_loop_response() {
        // one pole at 1 MHz in the loop: h = 1 / (1 + jf / 1 MHz)
        let mut p = Plot::default();
        p.x = (0..200).map(|k| 1e4 * 10f64.powf(k as f64 / 50.0)).collect();
        let h: Vec<(f64, f64)> = p.x.iter().map(|f| f / 1e6).map(|x| (1.0 / (1.0 + x * x), -x / (1.0 + x * x))).collect();
        p.c.insert("v(bsout)".into(), h.iter().map(|z| (0.5 * z.0, 0.5 * z.1)).collect());
        p.c.insert("v(bsoutn)".into(), h.iter().map(|z| (-0.5 * z.0, -0.5 * z.1)).collect());
        let (f3, fc, pm) = loop_of(&p, 1.0);
        assert!((f3.unwrap() / 1e6 - 1.0).abs() < 0.01 && (fc.unwrap() / 1e6 - 1.0).abs() < 0.01 && (pm.unwrap() - 90.0).abs() < 0.5);
    }
}
