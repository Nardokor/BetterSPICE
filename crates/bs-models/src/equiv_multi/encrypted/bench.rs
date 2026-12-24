//! Benches of the gate drivers, clamps, diodes, references, MOSFETs, buffers, load switches and supervisors: every figure of
//! a datasheet is measured on the finished record in the live engine, at the datasheet's own test condition and 25 C.
//!
//! A figure is never compared with the number the record was built from. A bench the engine cannot solve, or a figure the part
//! never reaches, counts as ten limits.

use super::ldo::{bench_circuit, El, Point};
use super::*;
use bs_engine::Waves;

pub(super) type Checks = Vec<(&'static str, f64, f64)>;

pub(super) fn put(c: &mut Checks, name: &'static str, got: Option<f64>, lim: f64) {
    c.push((name, got.filter(|x| x.is_finite()).map_or(10.0 * lim, f64::abs), lim));
}

/// The record among sources, one net name per pin (`0` is ground).
pub(super) struct Rig<'a> {
    equiv: &'a Value,
    pub(super) nets: Vec<String>,
}

impl<'a> Rig<'a> {
    /// `on`: (pin, net); every other pin hangs on a net of its own.
    pub(super) fn new(equiv: &'a Value, n: usize, on: &[(usize, &str)]) -> Self {
        let mut nets: Vec<String> = (0..n).map(|k| format!("x{k}")).collect();
        for (k, net) in on {
            nets[*k] = (*net).into();
        }
        Rig { equiv, nets }
    }
    pub(super) fn op(&self, els: &[El]) -> Option<Point> {
        bs_engine::analysis::op(&bench_circuit(self.equiv, &self.nets, els)?).ok().map(Point)
    }
    pub(super) fn tran(&self, els: &[El], stop: f64, step: f64) -> Option<Waves> {
        bs_engine::analysis::tran(&bench_circuit(self.equiv, &self.nets, els)?, stop, step).ok()
    }
    /// The capacitance seen at `net` at 1 MHz: the corner of 1 / (2 pi R C) with a source `VS` of `bias` behind R.
    pub(super) fn cap(&self, net: &'static str, bias: f64, near: f64, more: &[El]) -> Option<f64> {
        let w = 2.0 * std::f64::consts::PI * 1e6;
        let r = 1.0 / (w * near);
        let mut els = vec![dc("VS", bias, "vs"), ("RS", "res", json!({ "r": r }), vec!["vs", net])];
        els.extend_from_slice(more);
        let a = bs_engine::analysis::ac(&bench_circuit(self.equiv, &self.nets, &els)?, "VS", 1e6, 1.1e6, 10).ok()?;
        let db = a.series.iter().find(|s| s.name.eq_ignore_ascii_case(&format!("V({net})")))?.mag_db[0];
        let h = 10f64.powf(db / 20.0);
        (h < 1.0).then(|| (1.0 / (h * h) - 1.0).sqrt() / (w * r))
    }
    /// The capacitance between `from` and `to` at 1 MHz: the current into `to`, held at ground, while only `from` moves around
    /// `bias`. The resistor that reads the current is a thousandth of the impedance of `all`, the whole capacitance at `to`.
    fn cap_between(&self, from: &'static str, to: &'static str, bias: f64, all: f64) -> Option<f64> {
        let w = 2.0 * std::f64::consts::PI * 1e6;
        let r = 1e-3 / (w * all);
        let els = [dc("VS", bias, from), res("RS", r, to, "0")];
        let a = bs_engine::analysis::ac(&bench_circuit(self.equiv, &self.nets, &els)?, "VS", 1e6, 1.1e6, 10).ok()?;
        let db = a.series.iter().find(|s| s.name.eq_ignore_ascii_case(&format!("V({to})")))?.mag_db[0];
        Some(10f64.powf(db / 20.0) / (w * r))
    }
}

pub(super) fn dc(id: &'static str, v: f64, net: &'static str) -> El {
    (id, "vdc", json!({ "v": v }), vec![net, "0"])
}

/// A current into `net`.
pub(super) fn into(id: &'static str, i: f64, net: &'static str) -> El {
    (id, "idc", json!({ "i": i }), vec![net, "0"])
}

pub(super) fn res(id: &'static str, r: f64, a: &'static str, b: &'static str) -> El {
    (id, "res", json!({ "r": r }), vec![a, b])
}

/// One pulse: `v1` to `v2` after `delay`, back after `width`, both edges `edge` long.
pub(super) fn pulse(id: &'static str, net: &'static str, v1: f64, v2: f64, delay: f64, edge: f64, width: f64) -> El {
    (id, "vpulse", json!({ "v1": v1, "v2": v2, "delay": delay, "rise": edge, "fall": edge, "width": width, "period": 1e4 }), vec![net, "0"])
}

/// Up from `v1` to `v2` in `t` seconds and down again.
pub(super) fn ramp(id: &'static str, net: &'static str, v1: f64, v2: f64, t: f64) -> El {
    pulse(id, net, v1, v2, 0.0, t, 1e-3 * t)
}

pub(super) fn wave<'a>(w: &'a Waves, net: &str) -> Option<&'a Vec<f64>> {
    let name = format!("V({net})");
    w.series.iter().find(|s| s.name.eq_ignore_ascii_case(&name)).map(|s| &s.values)
}

/// `net` against `low`, sample by sample; `0` is ground.
fn between(w: &Waves, net: &str, low: &str) -> Option<Vec<f64>> {
    let a = wave(w, net)?;
    if low == "0" {
        return Some(a.clone());
    }
    Some(a.iter().zip(wave(w, low)?).map(|(x, y)| x - y).collect())
}

/// The first time from `t0` on where `y` goes through `level`, up or down.
pub(super) fn cross(t: &[f64], y: &[f64], level: f64, up: bool, t0: f64) -> Option<f64> {
    (1..y.len()).filter(|&k| t[k] >= t0).find_map(|k| {
        let (a, b) = (y[k - 1], y[k]);
        let hit = if up { a < level && b >= level } else { a > level && b <= level };
        hit.then(|| t[k - 1] + (level - a) / (b - a) * (t[k] - t[k - 1]))
    })
}

pub(super) fn at(t: &[f64], y: &[f64], x: f64) -> Option<f64> {
    let k = t.iter().position(|v| *v >= x)?;
    if k == 0 {
        return Some(y[0]);
    }
    Some(y[k - 1] + (y[k] - y[k - 1]) * (x - t[k - 1]) / (t[k] - t[k - 1]).max(1e-300))
}

/// Where `sweep` stands when `out` goes on and off again, both as fractions of `sup`.
fn flips(w: &Waves, sweep: &[f64], out: &[f64], sup: &[f64]) -> (Option<f64>, Option<f64>) {
    let y: Vec<f64> = out.iter().zip(sup).map(|(o, s)| if *s > 0.1 && *o > 0.5 * *s { 1.0 } else { 0.0 }).collect();
    let on = cross(&w.t, &y, 0.5, true, 0.0);
    let off = on.and_then(|t| cross(&w.t, &y, 0.5, false, t));
    (on.and_then(|t| at(&w.t, sweep, t)), off.and_then(|t| at(&w.t, sweep, t)))
}

// ---------------------------------------------------------------------------------------------------- gate drivers

/// The datasheet figures of a gate driver, SI units.
#[derive(Clone, Debug, Default)]
pub(super) struct Driver {
    /// supply of the tests
    pub vdd: f64,
    /// rising input threshold
    pub vth: Option<f64>,
    /// `vth` is a datasheet limit: the input is high from here
    pub vth_limit: bool,
    pub vhys: Option<f64>,
    pub uv: Option<f64>,
    pub uv_hys: Option<f64>,
    pub uv_off: Option<f64>,
    pub vb_uv: Option<f64>,
    pub src: Option<f64>,
    pub snk: Option<f64>,
    /// the output voltage of the current test as a fraction of the supply; `None`: at the rail
    pub half: Option<f64>,
    /// capacitor of the current test; `None`: a held output
    pub c: Option<f64>,
    pub tpd: Option<f64>,
    pub tpd_off: Option<f64>,
    /// dead time between the two outputs
    pub dt: Option<f64>,
    pub interlock: bool,
}

/// One output of a driver: input net, output net, its low side, its supply.
type Leg = (&'static str, &'static str, &'static str, &'static str);

fn legs(variant: &str) -> &'static [Leg] {
    match variant {
        "half_bridge" => &[("hin", "ho", "hs", "vb"), ("lin", "lo", "0", "vdd")],
        "high_boot" => &[("in", "ho", "hs", "vb")],
        _ => &[("in", "out", "0", "vdd")],
    }
}

/// The driver among its sources.
struct Stand<'a> {
    rig: Rig<'a>,
    legs: &'static [Leg],
    v: f64,
}

impl<'a> Stand<'a> {
    /// `map`: the pins in the order of the block.
    fn new(equiv: &'a Value, n: usize, variant: &str, map: &[usize], v: f64) -> Self {
        let names: &[&str] = match variant {
            "half_bridge" => &["hin", "lin", "vdd", "0", "ho", "hs", "lo", "vb"],
            "high_boot" => &["in", "vdd", "0", "ho", "hs", "vb"],
            _ => &["in", "vdd", "0", "out"],
        };
        let on: Vec<(usize, &str)> = map.iter().copied().zip(names.iter().copied()).collect();
        Stand { rig: Rig::new(equiv, n, &on), legs: legs(variant), v }
    }
    fn boot(&self) -> bool {
        self.legs.iter().any(|l| l.2 == "hs")
    }
    /// `els` with the supplies, a low level on the inputs it does not drive and a light load on the outputs it leaves free.
    fn stage(&self, mut e: Vec<El>) -> Vec<El> {
        let has = |e: &[El], net: &str| e.iter().any(|x| x.0.starts_with('V') && x.3[0] == net);
        for (id, net, volts) in [("VDD", "vdd", self.v), ("VB", "vb", self.v), ("VHS", "hs", 0.0)] {
            if (net == "vdd" || self.boot()) && !has(&e, net) {
                e.push(dc(id, volts, net));
            }
        }
        for (k, l) in self.legs.iter().enumerate() {
            if !has(&e, l.0) {
                e.push(dc(["VI1", "VI2"][k], 0.0, l.0));
            }
            if !has(&e, l.1) {
                e.push(res(["RO1", "RO2"][k], 1e5, l.1, l.2));
            }
        }
        e
    }
    /// The largest residual over the outputs.
    fn each(&self, f: impl Fn(&Leg) -> Option<f64>) -> Option<f64> {
        self.legs.iter().map(f).try_fold(0.0f64, |a, x| x.map(|x| a.max(x.abs())))
    }
    /// Input thresholds, rising and falling, by a slow ramp.
    fn input(&self, l: &Leg, top: f64) -> Option<(f64, f64)> {
        let t = 1e-3;
        let x = self.rig.tran(&self.stage(vec![ramp("VI", l.0, 0.0, top, t)]), 2.1 * t, t / 1000.0)?;
        let (on, off) = flips(&x, wave(&x, l.0)?, &between(&x, l.1, l.2)?, &between(&x, l.3, l.2)?);
        Some((on?, off?))
    }
    /// VDD thresholds, rising and falling, with the input high.
    fn supply(&self, l: &Leg, top: f64) -> Option<(f64, f64)> {
        let t = 1e-3;
        let mut els = vec![ramp("VDD", "vdd", 0.0, top, t), dc("VI", self.v, l.0)];
        if self.boot() {
            els.push(dc("VB", self.v.max(top) + 1.0, "vb"));
        }
        let x = self.rig.tran(&self.stage(els), 2.1 * t, t / 1000.0)?;
        let (on, off) = flips(&x, wave(&x, "vdd")?, &between(&x, l.1, l.2)?, &between(&x, l.3, l.2)?);
        Some((on?, off?))
    }
    /// The VB - HS threshold: HS comes down from a fixed VB, so the bootstrap diode stays off.
    fn bootstrap(&self, l: &Leg, near: f64) -> Option<f64> {
        let (t, vb) = (1e-3, self.v + 1.0 + 1.3 * near);
        let y = self.rig.tran(&self.stage(vec![dc("VB", vb, "vb"), ramp("VHS", "hs", vb, vb - 1.3 * near, t), dc("VI", self.v, l.0)]), 1.001 * t, t / 1000.0)?;
        let sup = between(&y, "vb", "hs")?;
        flips(&y, &sup, &between(&y, l.1, l.2)?, &sup).0
    }
    /// The peak output current: into a held output, or into the capacitor of the test.
    fn peak(&self, l: &Leg, w: &Driver, high: bool) -> Option<f64> {
        let v = self.v;
        if let Some(cl) = w.c {
            let edge = pulse("VI", l.0, if high { 0.0 } else { v }, if high { v } else { 0.0 }, 5e-8, 1e-10, 1.0);
            let x = self.rig.tran(&self.stage(vec![edge, ("CL", "cap", json!({ "c": cl }), vec![l.1, l.2])]), 5e-7, 5e-10)?;
            let o = between(&x, l.1, l.2)?;
            return (1..o.len()).filter(|&k| x.t[k] > x.t[k - 1] + 1e-12).map(|k| (cl * (o[k] - o[k - 1]) / (x.t[k] - x.t[k - 1])).abs()).reduce(f64::max);
        }
        let hold = w.half.map_or(if high { 0.0 } else { v }, |f| f * v);
        let p = self.rig.op(&self.stage(vec![dc("VI", if high { v } else { 0.0 }, l.0), dc("VO", hold, l.1)]))?;
        p.i("VO").map(f64::abs)
    }
    /// The output to 10 % going up and to 90 % going down, from `t0` on.
    fn step(&self, els: Vec<El>, l: &Leg, t0: f64, stop: f64) -> Option<(Option<f64>, Option<f64>)> {
        let x = self.rig.tran(&self.stage(els), stop, stop / 2000.0)?;
        let o = between(&x, l.1, l.2)?;
        Some((cross(&x.t, &o, 0.1 * self.v, true, t0), cross(&x.t, &o, 0.9 * self.v, false, t0)))
    }
}

/// The peak current of the first output, for the fit to correct the drive parameters.
pub(super) fn driver_peak(equiv: &Value, n: usize, variant: &str, map: &[usize], w: &Driver, high: bool) -> Option<f64> {
    let s = Stand::new(equiv, n, variant, map, w.vdd);
    s.peak(&s.legs[0], w, high)
}

/// Every figure of `w` measured on the record. The input stands at the supply when it is high.
pub(super) fn driver(equiv: &Value, n: usize, variant: &str, map: &[usize], w: &Driver) -> Checks {
    let s = Stand::new(equiv, n, variant, map, w.vdd);
    let v = w.vdd;
    let mut c = Checks::new();
    let top = (2.0 * w.vth.unwrap_or(1.65) + 1.0).min(v);
    if let Some(x) = w.vth {
        if w.vth_limit {
            put(&mut c, "input threshold", s.each(|l| Some(at_most(s.input(l, top)?.0, x))), LIM_BOUND);
        } else {
            put(&mut c, "input threshold", s.each(|l| Some(rel(s.input(l, top)?.0, x))), LIM_VTH);
        }
    }
    if let Some(x) = w.vhys {
        put(&mut c, "input hysteresis", s.each(|l| s.input(l, top).map(|(a, b)| rel(a - b, x))), LIM_HYS);
    }
    let top = 1.3 * w.uv.unwrap_or(4.5);
    if let Some(x) = w.uv {
        put(&mut c, "VDD UVLO", s.each(|l| Some(rel(s.supply(l, top)?.0, x))), LIM_UVLO);
    }
    if let Some(x) = w.uv_hys {
        put(&mut c, "VDD hysteresis", s.each(|l| s.supply(l, top).map(|(a, b)| rel(a - b, x))), LIM_HYS);
    }
    if let Some(x) = w.uv_off {
        put(&mut c, "VDD turn-off", s.each(|l| Some(rel(s.supply(l, top)?.1, x))), LIM_UVLO);
    }
    if let (Some(x), Some(l)) = (w.vb_uv, s.legs.iter().find(|l| l.2 == "hs")) {
        put(&mut c, "HB UVLO", s.bootstrap(l, x).map(|g| rel(g, x)), LIM_UVLO);
    }
    for (name, want, high) in [("source current", w.src, true), ("sink current", w.snk, false)] {
        if let Some(x) = want {
            put(&mut c, name, s.each(|l| s.peak(l, w, high).map(|g| rel(g, x))), LIM_DRIVE);
        }
    }
    let base = w.tpd.unwrap_or(20e-9).max(20e-9);
    let (t0, wide) = (10.0 * base, 10.0 * base + 4.0 * w.dt.unwrap_or(0.0));
    if let Some(x) = w.tpd {
        let one = |l: &Leg| s.step(vec![pulse("VI", l.0, 0.0, v, t0, 1e-10, wide)], l, 0.0, t0 + 2.0 * wide);
        put(&mut c, "propagation delay", s.each(|l| Some(rel(one(l)?.0? - t0, x))), LIM_TPD);
        if let Some(y) = w.tpd_off {
            put(&mut c, "turn-off delay", s.each(|l| Some(rel(one(l)?.1? - t0 - wide, y))), LIM_TPD);
        }
    }
    if let (Some(x), [a, b]) = (w.dt, s.legs) {
        // complementary inputs: from one output's turn-off to the other's turn-on, both ways round
        let both = |l: &Leg| s.step(vec![pulse("VI1", a.0, 0.0, v, t0, 1e-10, wide), pulse("VI2", b.0, v, 0.0, t0, 1e-10, wide)], l, 0.5 * t0, t0 + 2.0 * wide);
        let gap = both(a).zip(both(b)).and_then(|(h, l)| Some([h.0? - l.1?, l.0? - h.1?]));
        put(&mut c, "dead time", gap.map(|g| rel(g[0], x).max(rel(g[1], x))), LIM_DEAD);
    }
    if w.interlock && s.legs.len() == 2 {
        let p = s.rig.op(&s.stage(vec![dc("VI1", v, s.legs[0].0), dc("VI2", v, s.legs[1].0)]));
        let low = p.and_then(|p| Some(p.v("ho")?.abs().max(p.v("lo")?.abs()) < 0.1 * v));
        put(&mut c, "interlock", low.map(|ok| if ok { 0.0 } else { 1.0 }), LIM_DEAD);
    }
    c
}

// ---------------------------------------------------------------------------------------------------- clamps and diodes

/// The datasheet figures of a clamp, SI units.
#[derive(Clone, Debug, Default)]
pub(super) struct Clamp {
    pub vbr: f64,
    pub vclamp: f64,
    pub ipp: f64,
    pub cj: f64,
    /// bias of the capacitance test
    pub cj_v: f64,
    /// (stand-off voltage, leakage)
    pub leak: Option<(f64, f64)>,
    pub bidir: bool,
}

/// [breakdown at 1 mA, clamp voltage at IPP, capacitance, leakage] of the part between `hot` and `cold`.
pub(super) fn clamp_response(equiv: &Value, n: usize, hot: &[usize], cold: &[usize], w: &Clamp) -> [Option<f64>; 4] {
    let on: Vec<(usize, &str)> = hot.iter().map(|&k| (k, "io")).chain(cold.iter().map(|&k| (k, "0"))).collect();
    let rig = Rig::new(equiv, n, &on);
    let v_at = |i: f64| rig.op(&[into("IT", i, "io")]).and_then(|p| p.v("io"));
    [
        v_at(IBRK),
        v_at(w.ipp),
        rig.cap("io", w.cj_v, w.cj, &[]),
        w.leak.and_then(|(v, _)| rig.op(&[dc("VT", v, "io")]).and_then(|p| p.i("VT"))),
    ]
}

/// Every figure of `w` measured on the record, for a two-way clamp in both directions.
pub(super) fn clamp(equiv: &Value, n: usize, hot: &[usize], cold: &[usize], w: &Clamp) -> Checks {
    let mut ways = vec![clamp_response(equiv, n, hot, cold, w)];
    if w.bidir {
        ways.push(clamp_response(equiv, n, cold, hot, w));
    }
    let mut c = Checks::new();
    let mut fig = |name: &'static str, k: usize, want: f64, lim: f64| {
        let r = ways.iter().try_fold(0.0f64, |a, m| m[k].map(|g| a.max(rel(g, want))));
        put(&mut c, name, r, lim);
    };
    fig("breakdown", 0, w.vbr, LIM_VBRK);
    fig("clamp voltage", 1, w.vclamp, LIM_VCLAMP);
    fig("capacitance", 2, w.cj, LIM_CAP);
    if let Some((_, i)) = w.leak {
        fig("leakage", 3, i, LIM_LEAK);
    }
    // each further pin pair alone: it only conducts when the record ties its pins to the first pair
    if hot.len().max(cold.len()) > 1 {
        let one = |a: &[usize], b: &[usize], k: usize| {
            let (h, l) = (a[k % a.len()], b[k % b.len()]);
            Rig::new(equiv, n, &[(h, "io"), (l, "0")]).op(&[into("IT", IBRK, "io")]).and_then(|p| p.v("io"))
        };
        let r = (1..hot.len().max(cold.len())).try_fold(0.0f64, |x, k| {
            let y = rel(one(hot, cold, k)?, w.vbr);
            Some(x.max(if w.bidir { y.max(rel(one(cold, hot, k)?, w.vbr)) } else { y }))
        });
        put(&mut c, "breakdown per pin pair", r, LIM_VBRK);
    }
    c
}

/// Forward voltage at each (current, voltage) row; the capacitance at 0 V.
pub(super) fn diode(equiv: &Value, a: usize, k: usize, n: usize, rows: &[(f64, f64)], vrr: Option<f64>, cj: Option<f64>) -> Checks {
    let mut c = Checks::new();
    let rig = Rig::new(equiv, n, &[(a, "a"), (k, "0")]);
    if let Some(v) = vrr {
        // the rating is a minimum: the voltage at 1 mA backwards lies above it
        put(&mut c, "reverse voltage", rig.op(&[into("IT", -1e-3, "a")]).and_then(|p| p.v("a")).map(|g| at_least(-g, v)), LIM_BOUND);
    }
    for &(i, v) in rows {
        put(&mut c, "forward voltage", rig.op(&[into("IT", i, "a")]).and_then(|p| p.v("a")).map(|g| rel(g, v)), LIM_VF);
    }
    if let Some(x) = cj {
        put(&mut c, "capacitance", rig.cap("a", 0.0, x, &[]).map(|g| rel(g, x)), LIM_CAP);
    }
    c
}

// ---------------------------------------------------------------------------------------------------- references

/// Shunt reference: the voltage at the test current, the slope around the impedance test current.
pub(super) fn shunt(equiv: &Value, n: usize, k: usize, a: usize, v: f64, iz: f64, zz: Option<(f64, f64)>) -> Checks {
    let rig = Rig::new(equiv, n, &[(k, "k"), (a, "0")]);
    let at = |i: f64| rig.op(&[into("IZ", i, "k")]).and_then(|p| p.v("k"));
    let mut c = Checks::new();
    put(&mut c, "reference voltage", at(iz).map(|g| rel(g, v)), LIM_VOUT);
    if let Some((z, i)) = zz {
        put(&mut c, "dynamic impedance", at(1.1 * i).zip(at(0.9 * i)).map(|(b, a)| rel((b - a) / (0.2 * i), z)), LIM_IREF);
    }
    // with no supply it gives nothing
    put(&mut c, "no output without a supply", rig.op(&[res("RL", 1e3, "k", "0")]).and_then(|p| p.v("k")).map(|g| g / v), LIM_VOUT);
    c
}

/// The datasheet figures of a series reference, SI units.
#[derive(Clone, Debug, Default)]
pub(super) struct Series {
    pub vin: f64,
    pub vout: f64,
    /// (output impedance, load of the test)
    pub rout: Option<(f64, f64)>,
    pub ilim: Option<f64>,
    pub iq: Option<f64>,
    /// (line regulation per volt, relative; from, to)
    pub lnr: Option<(f64, f64, f64)>,
}

pub(super) fn series(equiv: &Value, n: usize, io: [usize; 3], w: &Series) -> Checks {
    let rig = Rig::new(equiv, n, &[(io[0], "in"), (io[1], "out"), (io[2], "0")]);
    let out = |vin: f64, i: f64| rig.op(&[dc("VIN", vin, "in"), into("IL", -i, "out")]).and_then(|p| p.v("out"));
    let mut c = Checks::new();
    put(&mut c, "output voltage", out(w.vin, 0.0).map(|g| rel(g, w.vout)), LIM_VOUT);
    if let Some((r, i)) = w.rout {
        put(&mut c, "output impedance", out(w.vin, 0.0).zip(out(w.vin, i)).map(|(a, b)| rel((a - b) / i, r)), LIM_IREF);
    }
    if let Some(x) = w.ilim {
        let p = rig.op(&[dc("VIN", w.vin, "in"), dc("VO", 0.0, "out")]);
        put(&mut c, "short-circuit current", p.and_then(|p| p.i("VO")).map(|g| rel(-g, x)), LIM_ILIM);
    }
    if let Some(x) = w.iq {
        put(&mut c, "supply current", rig.op(&[dc("VIN", w.vin, "in"), res("RL", 1e9, "out", "0")]).and_then(|p| p.i("VIN")).map(|g| rel(g, x)), LIM_IQ);
    }
    if let Some((x, lo, hi)) = w.lnr {
        put(&mut c, "line regulation", out(hi, 0.0).zip(out(lo, 0.0)).map(|(b, a)| rel((b - a) / (hi - lo) / w.vout, x)), LIM_LNR);
    }
    c
}

// ---------------------------------------------------------------------------------------------------- power MOSFETs

/// The datasheet figures of an N-channel MOSFET with their test conditions, SI units.
#[derive(Clone, Debug, Default)]
pub(super) struct Mos {
    /// (gate threshold, drain current) with gate and drain together
    pub vth: (f64, f64),
    /// (gate voltage, drain current, on-resistance)
    pub rds: Vec<(f64, f64, f64)>,
    /// (transconductance, drain current, drain voltage)
    pub gm: Option<(f64, f64, f64)>,
    /// (source to drain voltage, current)
    pub vsd: Option<(f64, f64)>,
    /// (breakdown voltage, current)
    pub vbr: Option<(f64, f64)>,
    /// (input capacitance, drain voltage)
    pub ciss: Option<(f64, f64)>,
    pub crss: Option<f64>,
    pub coss: Option<f64>,
}

/// `dgs`: drain, gate and source pin.
pub(super) fn mosfet(equiv: &Value, n: usize, dgs: [usize; 3], w: &Mos) -> Checks {
    let rig = Rig::new(equiv, n, &[(dgs[0], "d"), (dgs[1], "g"), (dgs[2], "0")]);
    let tied = Rig::new(equiv, n, &[(dgs[0], "d"), (dgs[1], "d"), (dgs[2], "0")]);
    let follow = Rig::new(equiv, n, &[(dgs[0], "d"), (dgs[1], "0"), (dgs[2], "s")]);
    let mut c = Checks::new();
    let (v, i) = w.vth;
    put(&mut c, "VGS(th)", tied.op(&[into("ID", i, "d")]).and_then(|p| p.v("d")).map(|g| rel(g, v)), LIM_VTH);
    for &(vgs, i, r) in &w.rds {
        put(&mut c, "Rds(on)", rig.op(&[dc("VG", vgs, "g"), into("ID", i, "d")]).and_then(|p| p.v("d")).map(|g| rel(g / i, r)), LIM_RDS);
    }
    if let Some((gm, i, vds)) = w.gm {
        // the source pulled down by the current: how far it moves for 2 % more
        let vgs = |k: f64| follow.op(&[dc("VD", vds - v, "d"), into("IS", -k * i, "s")]).and_then(|p| p.v("s")).map(|s| -s);
        put(&mut c, "transconductance", vgs(1.01).zip(vgs(0.99)).map(|(a, b)| rel(0.02 * i / (a - b), gm)), LIM_GM);
    }
    let off = |i: f64| rig.op(&[dc("VG", 0.0, "g"), into("ID", i, "d")]).and_then(|p| p.v("d"));
    if let Some((x, i)) = w.vsd {
        put(&mut c, "body diode", off(-i).map(|g| rel(-g, x)), LIM_VSD);
    }
    if let Some((x, i)) = w.vbr {
        put(&mut c, "breakdown", off(i).map(|g| rel(g, x)), LIM_VBRK);
    }
    if let Some((x, vds)) = w.ciss {
        put(&mut c, "Ciss", rig.cap("g", 0.0, x, &[dc("VD", vds, "d")]).map(|g| rel(g, x)), LIM_CAP);
        if let (Some(coss), Some(crss)) = (w.coss, w.crss) {
            let co = rig.cap("d", vds, coss, &[dc("VG", 0.0, "g")]);
            put(&mut c, "Coss", co.map(|g| rel(g, coss)), LIM_CAP);
            put(&mut c, "Crss", rig.cap_between("d", "g", vds, x).map(|g| rel(g, crss)), LIM_CAP);
        }
    }
    c
}

// ---------------------------------------------------------------------------------------------------- buffer

/// Propagation delay of an enabled buffer, 50 % to 50 %, both edges. `io`: input, enable (active low), output, supply, ground.
pub(super) fn buffer(equiv: &Value, n: usize, io: [usize; 5], vcc: f64, tpd: f64) -> Checks {
    let got = buffer_delay(equiv, n, io, vcc, tpd).map(|(a, b)| rel(a, tpd).max(rel(b, tpd)));
    let mut c = Checks::new();
    put(&mut c, "propagation delay", got, LIM_DELAY);
    c
}

/// Delay of the rising and the falling output edge, each at half the supply.
pub(super) fn buffer_delay(equiv: &Value, n: usize, io: [usize; 5], vcc: f64, tpd: f64) -> Option<(f64, f64)> {
    let rig = Rig::new(equiv, n, &[(io[0], "a"), (io[1], "0"), (io[2], "y"), (io[3], "vcc"), (io[4], "0")]);
    let (t0, wide) = (10.0 * tpd, 20.0 * tpd);
    let x = rig.tran(&[dc("VCC", vcc, "vcc"), pulse("VI", "a", 0.0, vcc, t0, 1e-11, wide), res("RL", 1e6, "y", "0")], t0 + 2.0 * wide, tpd / 50.0)?;
    let y = wave(&x, "y")?;
    Some((cross(&x.t, y, 0.5 * vcc, true, 0.0)? - t0, cross(&x.t, y, 0.5 * vcc, false, t0)? - t0 - wide))
}

// ---------------------------------------------------------------------------------------------------- load switches

/// The datasheet figures of a load switch, SI units.
#[derive(Clone, Debug, Default)]
pub(super) struct Switch {
    pub vin: f64,
    /// (on-resistance, load of the test)
    pub ron: (f64, f64),
    pub von: f64,
    /// `von` is a datasheet limit: the switch is on from here
    pub von_limit: bool,
    pub hys: Option<f64>,
    /// (time, from, to): the output between two fractions of the input; from 0 the time runs from the enable
    pub rise: Option<(f64, f64, f64)>,
    /// (resistor at ILIM, limit); the resistor is 0 when the limit is fixed
    pub ilim: Vec<(f64, f64)>,
    pub t_flt: Option<f64>,
}

/// `io`: input, output, enable, ground; `set`: the pin of the limit resistor.
pub(super) fn switch(equiv: &Value, n: usize, io: [usize; 4], set: Option<usize>, w: &Switch) -> Checks {
    let mut on = vec![(io[0], "in"), (io[1], "out"), (io[2], "en"), (io[3], "0")];
    if let Some(k) = set {
        on.push((k, "ilim"));
    }
    let rig = Rig::new(equiv, n, &on);
    let r_set = |r: f64| res("RS", r.max(1.0), "ilim", "0");
    // the resistor of the highest limit wherever the limit itself is not measured
    let far = w.ilim.iter().copied().reduce(|a, b| if b.1 > a.1 { b } else { a }).unwrap_or((1e4, f64::INFINITY));
    let von = (1.5 * w.von + w.hys.unwrap_or(0.0)).min(w.vin.max(1.2 * w.von));
    let stage = |r: f64, x: Vec<El>| -> Vec<El> {
        let mut e = x;
        e.push(dc("VIN", w.vin, "in"));
        e.push(r_set(r));
        if !e.iter().any(|q| q.0 == "VEN") {
            e.push(dc("VEN", von, "en"));
        }
        e
    };
    let mut c = Checks::new();
    let (ron, i) = w.ron;
    put(&mut c, "on-resistance", rig.op(&stage(far.0, vec![into("IL", -i, "out")])).and_then(|p| Some(rel((p.v("in")? - p.v("out")?) / i, ron))), LIM_RON);
    // a slow ramp at the enable
    let light = || res("RL", 1e4, "out", "0");
    let t = 1.0;
    let sweep = rig.tran(&stage(far.0, vec![ramp("VEN", "en", 0.0, 1.5 * w.von, t), light()]), 2.1 * t, t / 1000.0).map(|x| {
        let (Some(e), Some(o), Some(s)) = (wave(&x, "en"), wave(&x, "out"), wave(&x, "in")) else { return (None, None) };
        flips(&x, e, o, s)
    });
    let g = sweep.and_then(|s| s.0);
    if w.von_limit {
        put(&mut c, "enable threshold", g.map(|g| at_most(g, w.von)), LIM_BOUND);
    } else {
        put(&mut c, "enable threshold", g.map(|g| rel(g, w.von)), LIM_VON);
    }
    if let Some(h) = w.hys {
        put(&mut c, "enable hysteresis", sweep.and_then(|s| Some(rel(s.0? - s.1?, h))), LIM_SWHYS);
    }
    if let Some((x, a, b)) = w.rise {
        let t0 = 0.2 * x;
        let got = rig.tran(&stage(far.0, vec![pulse("VEN", "en", 0.0, von, t0, 1e-6 * x, 100.0 * x), light()]), 4.0 * x, x / 500.0).and_then(|y| {
            let o = wave(&y, "out")?;
            let from = if a > 0.0 { cross(&y.t, o, a * w.vin, true, 0.0)? } else { t0 };
            Some(cross(&y.t, o, b * w.vin, true, 0.0)? - from)
        });
        put(&mut c, "output rise time", got.map(|g| rel(g, x)), LIM_RISE);
    }
    for &(r, il) in &w.ilim {
        // the output held 1 V under the input, further down where the on-resistance alone keeps the current lower
        let drop = (3.0 * w.ron.0 * il).max(1.0).min(w.vin);
        let p = rig.op(&stage(r, vec![dc("VO", w.vin - drop, "out")]));
        put(&mut c, "current limit", p.and_then(|p| p.i("VO")).map(|g| rel(-g, il)), LIM_ILIM);
    }
    if let (Some(x), Some(&(r, il))) = (w.t_flt, w.ilim.first()) {
        // twice the load the limit allows: from the enable until the switch lets go
        let t0 = 0.05 * x;
        let got = rig.tran(&stage(r, vec![pulse("VEN", "en", 0.0, von, t0, 1e-6 * x, 100.0 * x), res("RL", 0.5 * w.vin / il, "out", "0")]), 2.5 * x, x / 500.0).and_then(|y| {
            let o = wave(&y, "out")?;
            let up = cross(&y.t, o, 0.25 * w.vin, true, 0.0)?;
            Some(cross(&y.t, o, 0.25 * w.vin, false, up)? - t0)
        });
        put(&mut c, "current-limit timeout", got.map(|g| rel(g, x)), LIM_TFLT);
    }
    c
}

// ---------------------------------------------------------------------------------------------------- supervisors

/// Reset threshold (falling), hysteresis and timeout of a 3-pin supervisor. `io`: supply, ground, output.
pub(super) fn supervisor(equiv: &Value, n: usize, io: [usize; 3], high: bool, vth: f64, hys: Option<f64>, delay: Option<f64>) -> Checks {
    let rig = Rig::new(equiv, n, &[(io[0], "in"), (io[1], "0"), (io[2], "ro")]);
    // the pull-up of an open-drain output, on a supply of its own
    let pull = [dc("VPU", 3.3, "pu"), res("RPU", 1e4, "ro", "pu")];
    let run = |src: El, stop: f64| -> Option<(Waves, Vec<f64>)> {
        let mut e = pull.to_vec();
        e.push(src);
        let x = rig.tran(&e, stop, stop / 4000.0)?;
        // 1 while the part is not in reset
        let y = wave(&x, "ro")?.iter().map(|v| if (*v > 1.65) != high { 1.0 } else { 0.0 }).collect();
        Some((x, y))
    };
    let mut c = Checks::new();
    let t = 100.0 * delay.unwrap_or(2e-4).max(1e-3);
    let fall = run(pulse("VIN", "in", 1.2 * vth, 0.8 * vth, 0.1 * t, t, 1e3 * t), 1.2 * t).and_then(|(x, y)| at(&x.t, wave(&x, "in")?, cross(&x.t, &y, 0.5, false, 0.1 * t)?));
    put(&mut c, "reset threshold", fall.map(|g| rel(g, vth)), LIM_SVTH);
    if let Some(h) = hys {
        let rise = run(pulse("VIN", "in", 0.8 * vth, 1.2 * vth, 0.0, t, 1e3 * t), 1.2 * t)
            .and_then(|(x, y)| at(&x.t, wave(&x, "in")?, cross(&x.t, &y, 0.5, true, 0.0)? - delay.unwrap_or(2e-4)));
        put(&mut c, "reset hysteresis", rise.zip(fall).map(|(a, b)| rel(a - b, h)), LIM_SHYS);
    }
    if let Some(d) = delay {
        let got = run(pulse("VIN", "in", 0.5 * vth, 1.2 * vth, 0.1 * d, 1e-6 * d, 1e3 * d), 3.0 * d).and_then(|(x, y)| cross(&x.t, &y, 0.5, true, 0.1 * d));
        put(&mut c, "reset timeout", got.map(|g| rel(g - 0.1 * d, d)), LIM_SDELAY);
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::equiv::{EquivJob, EquivOut};
    use crate::equiv_multi::DatasheetFamily;

    /// Every part with a record from the datasheet texts: catalogue id, part number, pins.
    const PARTS: &[(&str, &str, &str)] = &[
        ("3fc170fa1c3c50d9", "2N7002_0", "1 2 3"),
        ("146be19a722750de", "LM3724_4P63_TRANS", "RESET_N VCC MR_N GND_1 GND"),
        ("5c04085b79436619", "LM4040C25_TRANS", "CATHODE ANODE"),
        ("9793d6e0e4ff5be6", "LM5100A_TRAN", "Vdd HI LI Vss HB HO HS LO"),
        ("385d38e7884910c1", "LM5100B", "HB HI HO HS LI LO Vdd Vss"),
        ("92e137004f65f610", "LM5100C", "HB HI HO HS LI LO Vdd Vss"),
        ("9b22c037b2cf03e1", "LM5101A", "HB HI HO HS LI LO VDD VSS"),
        ("530ec7c2c61f8d89", "LM5101B", "HB HI HO HS LI LO VDD VSS"),
        ("1fd3d6db12b393f7", "LM5101C", "HB HI HO HS LI LO Vdd Vss"),
        ("52cb4d2b53498773", "LM5109B_TRANS", "VDD HI LI VSS HB HO HS LO"),
        ("40a2db3b1d595557", "LM5112", "IN IN_B IN_REF VCC OUT VEE"),
        ("91853ce4cbf7ced5", "LM5134A_TRANS", "VDD PILOT OUT IN INB VSS"),
        ("1939ff3494d167e6", "NCV451", "IN EN OUT GND"),
        ("941fe5f72fb9ea47", "NCV8411", "D G S Tj Tc Ta"),
        ("0c7329f514068dd5", "NCV84140", "VD IN CS CS_EN Tjunc TC TA OUT GND"),
        ("6fff0c15ce613b34", "REF6045", "VIN EN FILT SS OUT_S OUT_F GND_F GND_S"),
        ("cd777b2e60a94998", "REF6050", "VIN EN FILT SS OUT_S OUT_F GND_F GND_S"),
        ("308090b2af53d8f5", "SN74LVC125A_BUF", "A OE Y VCC GND"),
        ("b8363e4263152a15", "TPD1E01B04DPL", "IO1 IO2"),
        ("704d37c1b81bc3e6", "TPD1E01B04DPY", "IO1 IO2"),
        ("affe67f4c693270a", "TPS1653_TOP", "dVdT EN_N FLT_N GND ILIM IMON IN_0 IN_1 IN_2 MODE NC_0 NC_1 NC_2 OUT_0 OUT_1 OUT_2 P_IN PGOOD PowerPad SHDN_N UVLO"),
        ("77b32048b308025a", "TPS2511", "PWPD DM DP EN IN ILIM_SET OUT CS_B GND"),
        ("7523507fb7228576", "TPS2530_TRANS", "FLT_B EN IN OUT GND"),
        ("8b14aa7d1ee5fe2f", "TPS2543_TRANS", "IN DM_OUT DP_OUT ILIM_SEL EN CTL1 CTL2 CTL3 STATUS_B DP_IN DM_IN OUT FAULT_B GND ILIM_HI ILIM_LO PWPD"),
        ("13dfb2b7ca803e2c", "TPS25942A_TRANS", "DMODE dVdT EN_UVLO FLTb GND ILIM IMON IN0 IN1 IN2 IN3 IN4 OUT0 OUT1 OUT2 OUT3 OUT4 OVP PAD PGOOD PGTH"),
        ("f20833dcc9dd37eb", "TVS0500_TRANS", "IN_0 IN_1 IN_2 GND_0 GND_1 GND_2 PAD"),
        ("85bcb5dc4fa75ab2", "TVS0701_TRANS", "IN_0 IN_1 IN_2 IN_3 GND_0 GND_1 GND_2 GND_3 NC"),
        ("99e39734ad4a5f02", "TVS1400_TRANS", "IN_0 IN_1 IN_2 GND_0 GND_1 GND_2 PAD"),
        ("f6580f69a88af8e2", "TVS1401_TRANS", "IN_0 IN_1 IN_2 IN_3 GND_0 GND_1 GND_2 GND_3 NC"),
        ("7c7b10d40e84f742", "TVS1800_TRANS", "IN_0 IN_1 IN_2 GND_0 GND_1 GND_2 PAD"),
        ("a269311353e08607", "TVS1801_TRANS", "IN_0 IN_1 IN_2 IN_3 GND_0 GND_1 GND_2 GND_3 NC"),
        ("9826b1e3edc01164", "TVS2200_TRANS", "IN_0 IN_1 IN_2 GND_0 GND_1 GND_2 PAD"),
        ("75285bf2fdf5afc7", "TVS2201_TRANS", "IN_0 IN_1 IN_2 IN_3 GND_0 GND_1 GND_2 GND_3 NC"),
        ("23871a9ef8910db9", "TVS2700_TRANS", "IN_0 IN_1 IN_2 GND_0 GND_1 GND_2 PAD"),
        ("99057f6a0c9efe1b", "TVS2701_TRANS", "IN_0 IN_1 IN_2 IN_3 GND_0 GND_1 GND_2 GND_3 NC"),
        ("9cac1491716eed04", "TVS3300_TRANS", "IN GND"),
        ("e04b877e397a2e99", "TVS3301_TRANS", "IN_0 IN_1 IN_2 IN_3 GND_0 GND_1 GND_2 GND_3 NC"),
        ("3482d7d143feb0aa", "UCC27517_TRANS", "IN+ IN- GND OUT VDD"),
        ("169ac9be5226a3d2", "UCC27533_TRANS", "GND IN+ IN- OUT VDD"),
        ("f42c97e6dcc71543", "UCC27712_TRANS", "HI LI VDD COM HB HO HS LO"),
        ("872d9f4642e8b71c", "UCD7138_TRANS", "CTRL DTC GND IN OUT VCC VD"),
        ("1d7e62d753b699f9", "VB40100C-E3/4W_1", "A K"),
    ];

    fn real(mpn: &str) -> (EquivOut, usize) {
        let (id, mpn, names) = PARTS.iter().find(|p| p.1 == mpn).unwrap();
        let job = EquivJob { id: (*id).into(), mpn: (*mpn).into(), kind: "other".into(), path: std::path::PathBuf::from("x.lib"), line: 1, native_only: false, mode: "encrypted".into() };
        let pins: Vec<String> = names.split(' ').map(String::from).collect();
        (EncryptedFamily.fit(&job, &pins).unwrap_or_else(|| panic!("{mpn}: no record")), pins.len())
    }
    fn residual(c: &Checks, name: &str) -> f64 {
        c.iter().filter(|x| x.0 == name).map(|x| x.1).fold(f64::NAN, f64::max)
    }

    #[test]
    fn a_missing_tie_between_clamp_pins_is_seen() {
        let (o, n) = real("TVS0701_TRANS");
        let w = Clamp { vbr: 10.0, vclamp: 11.0, ipp: 30.0, cj: 77e-12, cj_v: 7.0, leak: None, bidir: true };
        let whole = o.equiv.unwrap();
        let ties: Vec<usize> = (0..).zip(whole["units"].as_array().unwrap()).filter(|(_, u)| u["type"] == "res").map(|(k, _)| k).collect();
        assert_eq!(ties.len(), 6, "{whole}");
        let (hot, cold): (Vec<usize>, Vec<usize>) = ((0..4).collect(), (4..8).collect());
        assert!(residual(&clamp(&whole, n, &hot, &cold, &w), "breakdown per pin pair") < LIM_VBRK);
        for k in ties {
            let mut e = whole.clone();
            e["units"].as_array_mut().unwrap().remove(k);
            assert!(residual(&clamp(&e, n, &hot, &cold, &w), "breakdown per pin pair") > LIM_VBRK, "tie {k} of {whole}");
        }
    }

    #[test]
    fn the_2n7002_meets_its_body_diode_and_on_resistance_closely() {
        let (o, n) = real("2N7002_0");
        let w = Mos { vth: (2.0, 1e-3), rds: vec![(10.0, 1e-3, 5.0)], gm: None, vsd: Some((0.85, 0.3)), vbr: None, ciss: None, coss: None, crss: None };
        let c = mosfet(o.equiv.as_ref().unwrap(), n, [2, 0, 1], &w);
        assert!(residual(&c, "body diode") < 0.0118 && residual(&c, "Rds(on)") < 0.01, "{c:?}");
    }

    #[test]
    fn every_part_read_from_a_text_meets_its_datasheet_in_the_engine() {
        let mut bad = Vec::new();
        for (id, mpn, _) in PARTS {
            let (o, n) = real(mpn);
            assert!(super::super::nodes_match(o.equiv.as_ref().unwrap(), n), "{mpn}: {}", o.equiv.as_ref().unwrap());
            super::super::note_checked(id, &o, &mut bad);
        }
        assert!(bad.is_empty(), "{} of {} out of limit:\n{}", bad.len(), PARTS.len(), bad.join("\n"));
    }

    #[test]
    fn every_small_part_read_from_a_pdf_meets_its_datasheet_in_the_engine() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/model-index/encrypted_figures.json");
        let j: Value = serde_json::from_str(&std::fs::read_to_string(path).expect("figures file")).expect("json");
        let (mut n, mut bad) = (0, Vec::new());
        for g in j["groups"].as_array().unwrap().iter().filter(|g| SMALL.contains(&g["family"].as_str().unwrap())) {
            for (id, p) in g["parts"].as_object().unwrap() {
                let mpn = p["mpn"].as_str().unwrap();
                let job = EquivJob { id: id.clone(), mpn: mpn.into(), kind: "other".into(), path: std::path::PathBuf::from("x.lib"), line: 1, native_only: false, mode: "encrypted".into() };
                let pins: Vec<String> = p["pins"].as_str().unwrap().split(' ').map(String::from).collect();
                let o = EncryptedFamily.fit(&job, &pins).unwrap_or_else(|| panic!("{mpn}: no record"));
                n += 1;
                assert!(super::super::nodes_match(o.equiv.as_ref().unwrap(), pins.len()), "{mpn}: {}", o.equiv.as_ref().unwrap());
                super::super::note_checked(id, &o, &mut bad);
                super::super::note_text(&o, &mut bad);
            }
        }
        assert!(n >= 9, "{n} parts");
        assert!(bad.is_empty(), "{} of {n} out of limit:\n{}", bad.len(), bad.join("\n"));
    }

    /// The families of the figures file without a test of their own.
    const SMALL: &[&str] = &["reference", "two_lead", "supervisor", "mosfet", "terminator", "driver", "lowside", "small"];

    /// The records of the first version, which compared each figure with the number it was built from.
    #[test]
    fn the_old_records_are_out_of_limit() {
        // 2N7002_0: the junction of the transistor behind RD
        let is = 0.3 / (0.85f64 / 0.025864186).exp();
        let old = json!({ "type": "nmos", "variant": "power", "p": { "vto": 2.0, "kp": 0.1, "rd": 3.75, "bodyDiode": 0.0, "is": is }, "pins": [2, 0, 1] });
        let w = Mos { vth: (2.0, 1e-3), rds: vec![(10.0, 0.5, 5.0)], gm: Some((0.2, 0.2, 10.0)), vsd: Some((0.85, 0.3)), vbr: Some((90.0, 1e-4)), ciss: Some((6e-11, 10.0)), ..Default::default() };
        let c = mosfet(&old, 3, [2, 0, 1], &w);
        assert!((residual(&c, "body diode") - 1.13 / 0.85).abs() < 0.02, "1.98 V against 0.85 V: {c:?}");
        for name in ["breakdown", "Ciss"] {
            let lim = c.iter().find(|x| x.0 == name).unwrap().2;
            assert!(residual(&c, name) > lim, "{name}: {c:?}");
        }
        // UCC27712: threshold in the middle of the hysteresis, drive currents for a 10 V supply, dead time on every turn-on
        let p = json!({ "vdd_uvlo": 8.9, "vdd_hys": 0.5, "vb_uvlo": 8.2, "vth": 2.0, "vhys": 0.8, "src_a": 1.8, "snk_a": 2.8, "tpd": 1e-7, "deadtime": 1.5e-7 });
        let map = [0, 1, 2, 3, 5, 6, 7, 4];
        let old = json!({ "type": "gatedrv", "variant": "half_bridge", "p": p, "pins": map });
        let w = Driver { vdd: 15.0, vth: Some(2.0), vth_limit: false, vhys: Some(0.8), uv: Some(8.9), uv_hys: Some(0.5), uv_off: Some(8.4), vb_uv: Some(8.2), src: Some(1.8), snk: Some(2.8), tpd: Some(1e-7), dt: Some(1.5e-7), interlock: true, ..Default::default() };
        let c = driver(&old, 8, "half_bridge", &map, &w);
        for name in ["input threshold", "source current", "sink current", "propagation delay", "interlock"] {
            let lim = c.iter().find(|x| x.0 == name).unwrap().2;
            assert!(residual(&c, name) > lim, "{name}: {c:?}");
        }
        // TPD1E01B04: the series resistance twice and a forward drop on top
        let p = json!({ "bv": 6.4, "rs": (15.0 - 6.4 - 0.025864186 * 16e3f64.ln()) / 16.0, "cj0": 0.38e-12 });
        let old = json!({ "type": "multi", "nodes": 1, "p": {}, "units": [{ "type": "diode", "p": p, "pins": [2, 0] }, { "type": "diode", "p": p, "pins": [2, 1] }] });
        let c = clamp(&old, 2, &[0], &[1], &Clamp { vbr: 6.4, vclamp: 15.0, ipp: 16.0, cj: 0.18e-12, cj_v: 0.0, leak: None, bidir: true });
        assert!(residual(&c, "clamp voltage") > 0.4, "{c:?}");
        // TVS0500: one clamp per pin pair, three times the capacitance
        let p = json!({ "bv": 7.9, "rs": (9.2 - 7.9 - 0.025864186 * 43e3f64.ln()) / 43.0, "cj0": 155e-12, "is": 7e-11 });
        let unit = |a: usize, b: usize| json!({ "type": "diode", "p": p, "pins": [a, b] });
        let old = json!({ "type": "multi", "nodes": 0, "p": {}, "units": [unit(3, 0), unit(4, 1), unit(5, 2)] });
        let c = clamp(&old, 7, &[0, 1, 2], &[3, 4, 5], &Clamp { vbr: 7.9, vclamp: 9.2, ipp: 43.0, cj: 155e-12, cj_v: 5.0, leak: Some((5.0, 7e-11)), bidir: false });
        assert!(residual(&c, "capacitance") > LIM_CAP, "{c:?}");
        // LM4040C25: a source that also drives
        let old = json!({ "type": "vref", "p": { "v": 2.5, "rout": 0.3 }, "pins": [0, 1] });
        let c = shunt(&old, 2, 0, 1, 2.5, 1e-4, Some((0.3, 1e-3)));
        assert!(residual(&c, "no output without a supply") > 0.9, "{c:?}");
        // TPS2530: the rise time taken as the whole ramp, no limit, no hysteresis
        let old = json!({ "type": "loadsw", "variant": "loadsw", "p": { "ron": 0.097, "von": 2.0, "t_rise": 450e-6, "qod": 0.0 }, "pins": [2, 3, 1, 4] });
        let w = Switch { vin: 5.0, ron: (0.097, 0.5), von: 2.0, von_limit: true, hys: Some(0.09), rise: Some((450e-6, 0.1, 0.9)), ilim: vec![(0.0, 1.0)], t_flt: None };
        let c = switch(&old, 5, [2, 3, 1, 4], None, &w);
        assert!(residual(&c, "current limit") > 1.0 && residual(&c, "enable hysteresis") > 0.9 && residual(&c, "output rise time") > 0.3, "{c:?}");
    }

    #[test]
    fn a_part_the_engine_cannot_measure_is_out_of_limit() {
        // no conduction at all: every figure counts ten limits
        let none = json!({ "type": "res", "p": { "r": 1e12 }, "pins": [0, 1] });
        let c = clamp(&none, 2, &[0], &[1], &Clamp { vbr: 6.4, vclamp: 15.0, ipp: 16.0, cj: 1e-12, cj_v: 0.0, leak: None, bidir: false });
        assert!(c.iter().all(|x| x.1 >= x.2), "{c:?}");
        let c = supervisor(&none, 3, [0, 1, 2], false, 4.63, None, Some(0.19));
        assert!(c.iter().all(|x| x.1 >= 10.0 * x.2 * 0.999), "{c:?}");
    }
}
