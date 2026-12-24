//! Small parts of one kind each, built from datasheet values: a window comparator, a detector with a delay capacitor, isolated
//! digital inputs, line drivers with a gain resistor, a fully differential amplifier and a supply filter.
//!
//! Every record is a `multi` of sources, `comparator`, `gatedrv` and `vswitch` blocks after the block diagram of the datasheet, and every
//! figure is measured on it in the live engine. A builder takes the figures twice: those it builds from, and those it measures against,
//! so a test can plant a wrong one.

use super::bench::{at, cross, dc, into, pulse, put, ramp, res, wave, Checks, Rig};
use super::*;

const LIM_TH: f64 = 0.01;
const LIM_HY: f64 = 0.10;
const LIM_FIG: f64 = 0.10;
const LIM_TIME: f64 = 0.15;
const LIM_LEVEL: f64 = 0.10;

/// Units under construction, on top of the part's `n` pins.
struct Units {
    n: usize,
    nodes: usize,
    units: Vec<Value>,
}

impl Units {
    fn new(n: usize) -> Units {
        Units { n, nodes: n, units: Vec::new() }
    }
    fn node(&mut self) -> usize {
        self.nodes += 1;
        self.nodes - 1
    }
    fn source(&mut self, out: &str, expr: String, pins: &[usize]) {
        self.units.push(json!({ "type": "bsrc", "p": { "out": out, "expr": expr }, "pins": pins }));
    }
    fn res(&mut self, a: usize, b: usize, r: f64) {
        self.units.push(json!({ "type": "res", "p": { "r": r }, "pins": [a, b] }));
    }
    /// 1 V of `rail` at the node returned while `pin` is over `up`, until it falls under `down`; `delay` seconds after each edge.
    fn level(&mut self, pin: usize, gnd: usize, rail: usize, up: f64, down: f64, delay: (f64, f64)) -> usize {
        let (q, l) = (self.node(), self.node());
        self.units.push(json!({ "type": "gatedrv", "variant": "low", "p": { "vth": 0.5 * (up + down), "vhys": up - down, "vdd_uvlo": 0.2, "vdd_hys": 0.1, "tpd": delay.0, "tpd_off": delay.1, "iq": 0, "src_a": 10, "snk_a": 10 }, "pins": [pin, rail, gnd, q] }));
        self.source("v", "limit(v(2,1)/max(v(3,1),0.1),0,1)".into(), &[l, gnd, q, rail]);
        l
    }
    /// An open-drain output: `ron` to ground while the level `l` is under one half (`low_on`), or over it.
    fn drain(&mut self, pin: usize, gnd: usize, l: usize, ron: f64, low_on: bool) {
        let (von, voff) = if low_on { (0.4, 0.6) } else { (0.6, 0.4) };
        self.units.push(json!({ "type": "vswitch", "p": { "von": von, "voff": voff, "ron": ron, "roff": 1e10 }, "pins": [pin, gnd, l, gnd] }));
    }
    fn done(self) -> Value {
        json!({ "type": "multi", "nodes": self.nodes - self.n, "p": {}, "units": self.units })
    }
}

/// Reads the figures and keeps their keys for the page list.
struct Figs<'a> {
    f: &'a PartFacts,
    used: std::cell::RefCell<Vec<&'static str>>,
}

impl Figs<'_> {
    fn get(&self, k: &'static str) -> Option<f64> {
        let x = self.f.v(k);
        if x.is_some() && !self.used.borrow().contains(&k) {
            self.used.borrow_mut().push(k);
        }
        x
    }
}

struct Made {
    equiv: Value,
    checks: Checks,
    figs: Vec<String>,
    open: Vec<&'static str>,
}

/// The input voltages at which `out` rises and falls while `sweep` goes slowly up and down.
fn flips(rig: &Rig, mut els: Vec<super::ldo::El>, id: &'static str, sweep: &'static str, out: &str, range: (f64, f64), level: f64) -> Option<(f64, f64)> {
    let t = 0.05;
    els.retain(|e| e.0 != id);
    els.push(ramp(id, sweep, range.0, range.1, t));
    let x = rig.tran(&els, 2.01 * t, t / 4000.0)?;
    let (v, o) = (wave(&x, sweep)?, wave(&x, out)?);
    let up = cross(&x.t, o, level, true, 1e-6).and_then(|k| at(&x.t, v, k))?;
    let down = cross(&x.t, o, level, false, 1e-6).and_then(|k| at(&x.t, v, k))?;
    Some((up, down))
}

fn window(up: &[String], src: &Figs, f: &Figs) -> Option<Made> {
    let one = |n: &str| up.iter().position(|x| x == n);
    let (vdd, a, b, oa, ob, gnd) = (one("VDD")?, one("INA")?, one("INB")?, one("OUTA")?, one("OUTB")?, one("GND")?);
    let (vt, hy, iq, vdd0) = (src.get("vth")?, src.get("hys")?, src.get("iq")?, src.get("vin_nom")?);
    let (vol, iol) = (src.get("vol_max")?, src.get("iol")?);
    let (td, tu) = (src.get("tpd_hl")?, src.get("tpd_lh")?);
    let ron = INSIDE * vol / iol;
    let mut u = Units::new(up.len());
    let la = u.level(a, gnd, vdd, vt, vt - hy, (tu, td));
    let lb = u.level(b, gnd, vdd, vt, vt - hy, (td, tu));
    u.drain(oa, gnd, la, ron, true);
    u.drain(ob, gnd, lb, ron, false);
    u.source("i", format!("{iq}*limit(v(0,1),0,1)"), &[vdd, gnd]);
    let equiv = u.done();
    // from here on the figures the record is measured against
    let (vt, hy, iq, vdd0) = (f.get("vth")?, f.get("hys")?, f.get("iq")?, f.get("vin_nom")?);
    let (vol, iol) = (f.get("vol_max")?, f.get("iol")?);
    let (td, tu) = (f.get("tpd_hl")?, f.get("tpd_lh")?);
    let rig = Rig::new(&equiv, up.len(), &[(vdd, "vdd"), (a, "a"), (b, "b"), (oa, "oa"), (ob, "ob"), (gnd, "0")]);
    let base = || vec![dc("VDD", vdd0, "vdd"), dc("VA", 0.5, "a"), dc("VB", 0.3, "b"), res("RA", 1e5, "oa", "pu"), res("RB", 1e5, "ob", "pu"), dc("VPU", vdd0, "pu")];
    let mut c = Checks::new();
    let half = 0.5 * vdd0;
    let ga = flips(&rig, base(), "VA", "a", "oa", (0.5 * vt, 1.5 * vt), half);
    let gb = flips(&rig, base(), "VB", "b", "ob", (0.5 * vt, 1.5 * vt), half);
    put(&mut c, "threshold up, A", ga.map(|g| rel(g.0, vt)), LIM_TH);
    put(&mut c, "hysteresis, A", ga.map(|g| rel(g.0 - g.1, hy)), LIM_HY);
    put(&mut c, "threshold up, B", gb.map(|g| rel(g.1, vt)), LIM_TH);
    put(&mut c, "hysteresis, B", gb.map(|g| rel(g.1 - g.0, hy)), LIM_HY);
    for (net, id, v, name) in [("oa", "VA", 0.3, "low output, A"), ("ob", "VB", 0.5, "low output, B")] {
        let mut e = base();
        e.retain(|x| x.0 != id);
        e.extend([dc(id, v, if id == "VA" { "a" } else { "b" }), into("IL", iol, net)]);
        put(&mut c, name, rig.op(&e).and_then(|p| p.v(net)).map(|v| at_most(v, vol)), LIM_BOUND);
    }
    put(&mut c, "supply current", rig.op(&base()).and_then(|p| p.i("VDD")).map(|i| rel(i, iq)), LIM_IQ);
    // 10 mV over and under the thresholds, 10 kohm pull-up
    let mut e = base();
    e.retain(|x| x.0 != "VA" && x.0 != "RA");
    e.extend([pulse("VA", "a", vt + 0.01, vt - hy - 0.01, 1e-5, 1e-8, 2e-4), res("RA", 1e4, "oa", "pu")]);
    let x = rig.tran(&e, 4e-4, 1e-7);
    let t = x.as_ref().and_then(|x| {
        let o = wave(x, "oa")?;
        let a = cross(&x.t, o, half, false, 0.0)?;
        Some((a - 1e-5, cross(&x.t, o, half, true, a)? - 2.1e-4))
    });
    put(&mut c, "delay to low", t.map(|t| rel(t.0, td)), LIM_TIME);
    put(&mut c, "delay to high", t.map(|t| rel(t.1, tu)), LIM_TIME);
    Some(Made { equiv, checks: c, figs: vec![format!("threshold {}, hysteresis {}", mv(vt), mv(hy)), "OUTA low under it, OUTB low over it".into(), format!("delay {} and {}", dur(td), dur(tu)), format!("supply current {}", amp(iq))], open: vec!["undervoltage lockout"] })
}

fn detector(up: &[String], src: &Figs, f: &Figs) -> Option<Made> {
    let one = |n: &str| up.iter().position(|x| x == n);
    let (vin, out, cd, gnd) = (one("INPUT")?, one("RESET_N")?, one("CD")?, one("GND")?);
    let (vd, hy, rd, kc) = (src.get("vth")?, src.get("hys")?, src.get("r_dly")?, src.get("k_cd")?);
    let (vol, iol, icd, vcd) = (src.get("vol")?, src.get("iol")?, src.get("i_cd")?, src.get("v_cd")?);
    let q = [(src.get("iq_v1")?, src.get("iq_1")?), (src.get("iq_v2")?, src.get("iq_2")?)];
    let mut u = Units::new(up.len());
    // the level is read from a copy: the block's input resistance would take more than the part
    let copy = u.node();
    u.source("v", "v(2,1)".into(), &[copy, gnd, vin]);
    let l = u.level(copy, gnd, vin, vd + hy, vd, (0.0, 0.0));
    // the delay pin: up through the resistance, down through a switch while the input is low; its level against the input
    // only while the input is good: held low, the pin takes no supply current through it
    u.source("i", format!("limit(v(2,3),0,1)*v(0,1)/{rd}"), &[vin, cd, l, gnd]);
    u.drain(cd, gnd, l, vcd / icd, true);
    let (s, one_v) = (u.node(), u.node());
    u.source("v", "v(2,1)/max(v(3,1),0.1)".into(), &[s, gnd, cd, vin]);
    u.source("v", "1".into(), &[one_v, gnd]);
    let r = u.level(s, gnd, one_v, kc + 0.01, kc - 0.01, (0.0, 0.0));
    u.drain(out, gnd, r, vol / iol, true);
    // two points of the supply current, less what the delay resistance takes while the pin is held low
    let g = (q[1].1 - q[0].1) / (q[1].0 - q[0].0);
    u.source("i", format!("max({}+{g}*v(0,1),0)*limit(v(0,1),0,1)", q[0].1 - g * q[0].0), &[vin, gnd]);
    let equiv = u.done();
    // from here on the figures the record is measured against
    let (vd, hy, rd, kc) = (f.get("vth")?, f.get("hys")?, f.get("r_dly")?, f.get("k_cd")?);
    let (vol, iol, icd, vcd) = (f.get("vol")?, f.get("iol")?, f.get("i_cd")?, f.get("v_cd")?);
    let q = [(f.get("iq_v1")?, f.get("iq_1")?), (f.get("iq_v2")?, f.get("iq_2")?)];
    let rig = Rig::new(&equiv, up.len(), &[(vin, "in"), (out, "out"), (cd, "cd"), (gnd, "0")]);
    let base = |v: f64| vec![dc("VIN", v, "in"), res("RP", 4.7e5, "out", "pu"), dc("VPU", 5.0, "pu")];
    let mut c = Checks::new();
    let g = flips(&rig, base(vd), "VIN", "in", "out", (0.7 * vd, 1.2 * vd), 2.5);
    put(&mut c, "detect voltage", g.map(|g| rel(g.1, vd)), LIM_TH);
    put(&mut c, "hysteresis", g.map(|g| rel(g.0 - g.1, hy)), LIM_HY);
    put(&mut c, "low output", rig.op(&[base(0.8 * vd), vec![into("IL", iol, "out")]].concat()).and_then(|p| p.v("out")).map(|v| rel(v, vol)), LIM_FIG);
    for (v, i) in q {
        put(&mut c, "supply current", rig.op(&base(v)).and_then(|p| p.i("VIN")).map(|x| rel(x, i)), LIM_IQ);
    }
    put(&mut c, "delay pin sink current", rig.op(&[base(1.5), vec![dc("VC", vcd, "cd")]].concat()).and_then(|p| p.i("VC")).map(|x| rel(x.abs(), icd)), LIM_FIG);
    // 100 nF: the time to the threshold of the delay pin
    let vh = 1.3 * vd;
    let tau = -(1.0 - kc).ln() * rd * 1e-7;
    let mut e = base(vh);
    e.retain(|x| x.0 != "VIN");
    e.extend([pulse("VIN", "in", 0.8 * vd, vh, 1e-3, 1e-6, 1e2), ("CD", "cap", json!({ "c": 1e-7 }), vec!["cd", "0"])]);
    let t = rig.tran(&e, 2.0 * tau, tau / 2000.0).and_then(|x| cross(&x.t, wave(&x, "out")?, 2.5, true, 1.1e-3)).map(|t| t - 1e-3);
    put(&mut c, "release delay with 100 nF", t.map(|t| rel(t, tau)), LIM_TIME);
    Some(Made { equiv, checks: c, figs: vec![format!("detect voltage {} V", n3(vd)), format!("hysteresis {}", mv(hy)), format!("delay from {} Mohm at CD to {} VIN", n3(rd / 1e6), n3(kc)), format!("output {} at {}", mv(vol), amp(iol))], open: vec![] })
}

fn isolated_input(up: &[String], src: &Figs, f: &Figs) -> Option<Made> {
    let one = |n: &str| up.iter().position(|x| x == n);
    let n = up.len();
    let two = one("IN1").is_some();
    let sets: Vec<[usize; 4]> = if two { vec![[one("SENSE1")?, one("IN1")?, one("FGND1")?, one("OUT1")?], [one("SENSE2")?, one("IN2")?, one("FGND2")?, one("OUT2")?]] } else { vec![[one("SENSE")?, one("IN")?, one("FGND")?, one("OUT")?]] };
    let (vcc, gnd, en) = (one("VCC1")?, one("GND1").or(one("GND1_0"))?, one("EN")?);
    let (il, rs, th, tl) = (src.get("i_in")?, src.get("r_sense")?, src.get("vih")?, src.get("vil")?);
    let (iq, t1, t0, _) = (src.get("iq")?, src.get("tpd_lh")?, src.get("tpd_hl")?, src.get("vin_nom")?);
    let (vo, io) = (src.get("vol_max")?, src.get("iol")?);
    let ron = INSIDE * vo / io;
    let mut u = Units::new(n);
    // the enable: high from 70 % of the supply, low under 30 %
    let (e0, one_v) = (u.node(), u.node());
    u.source("v", "v(2,1)/max(v(3,1),0.1)".into(), &[e0, gnd, en, vcc]);
    u.source("v", "1".into(), &[one_v, gnd]);
    u.res(en, vcc, 1e6);
    let e = u.level(e0, gnd, one_v, 0.55, 0.45, (17e-9, 17e-9));
    let vs = il * rs;
    for [s, i, g, o] in &sets {
        // the part draws through IN until the sense resistor drops its voltage; under 2 V it draws less
        let k = 0.1;
        u.source("i", format!("limit({k}*({}-v(2,0)),0,limit(v(0,1)/300,0,0.02))", vs * (1.0 + 1.0 / (k * rs))), &[*i, *g, *s]);
        u.res(*s, *g, 1e8);
        u.res(*g, gnd, 1e9);
        let five = u.node();
        u.source("v", "5".into(), &[five, *g]);
        let l = u.level(*s, *g, five, th, tl, (t1, t0));
        let d = u.node();
        u.source("v", "v(2,3)".into(), &[d, gnd, l, *g]);
        // push-pull while enabled, open else
        u.source("i", format!("v(3,1)*limit((v(2,1)*v(4,1)-v(0,1))/{ron},-0.05,0.05)"), &[*o, gnd, d, e, vcc]);
        let last = u.units.len() - 1;
        u.units[last]["p"]["expr"] = json!(format!("v(3,1)*limit((v(0,1)-v(2,1)*v(4,1))/{ron},-0.05,0.05)"));
        u.res(*o, gnd, 1e9);
    }
    u.source("i", format!("{iq}*limit(v(0,1),0,1)"), &[vcc, gnd]);
    let equiv = u.done();
    // from here on the figures the record is measured against
    let (il, rs, th, tl) = (f.get("i_in")?, f.get("r_sense")?, f.get("vih")?, f.get("vil")?);
    let (iq, t1, t0, vcc0) = (f.get("iq")?, f.get("tpd_lh")?, f.get("tpd_hl")?, f.get("vin_nom")?);
    let (vo, io) = (f.get("vol_max")?, f.get("iol")?);
    let mut c = Checks::new();
    for k in 0..sets.len() {
        let mut on = vec![(vcc, "vcc"), (gnd, "0"), (en, "en")];
        for (j, q) in sets.iter().enumerate() {
            on.extend(if j == k { [(q[0], "s"), (q[1], "i"), (q[2], "0"), (q[3], "o")] } else { [(q[0], "s2"), (q[1], "i2"), (q[2], "0"), (q[3], "o2")] });
        }
        let rig = Rig::new(&equiv, n, &on);
        let base = |v: f64| vec![dc("VCC", vcc0, "vcc"), dc("VEN", vcc0, "en"), dc("VF", v, "s"), res("RS", rs, "s", "i"), res("RL", 1e6, "o", "0"), res("R2", rs, "s2", "i2")];
        put(&mut c, "input current", rig.op(&base(24.0)).and_then(|p| p.i("VF")).map(|i| rel(i, il)), LIM_FIG);
        let g = flips(&rig, base(24.0), "VF", "s", "o", (0.5 * tl, 1.5 * th), 0.5 * vcc0);
        put(&mut c, "high-level threshold", g.map(|g| rel(g.0, th)), 0.02);
        put(&mut c, "low-level threshold", g.map(|g| rel(g.1, tl)), 0.02);
        let of = |v: f64, i: f64| rig.op(&[base(v), vec![into("IO", i, "o")]].concat()).and_then(|p| p.v("o"));
        put(&mut c, "low output", of(0.0, io).map(|v| at_most(v, vo)), LIM_BOUND);
        put(&mut c, "high output", of(24.0, -io).map(|v| at_most(vcc0 - v, vo)), LIM_BOUND);
        put(&mut c, "supply current", rig.op(&base(24.0)).and_then(|p| p.i("VCC")).map(|i| rel(i, iq)), LIM_IQ);
        let mut q = base(24.0);
        q.retain(|x| x.0 != "VF");
        q.push(pulse("VF", "s", 0.0, 24.0, 1e-6, 1e-8, 1e-6));
        let t = rig.tran(&q, 3e-6, 2e-9).and_then(|x| {
            let (i, o) = (wave(&x, "s")?, wave(&x, "o")?);
            let a = cross(&x.t, o, 0.5 * vcc0, true, 0.0)?;
            Some((a - cross(&x.t, i, th, true, 0.0)?, cross(&x.t, o, 0.5 * vcc0, false, a)? - cross(&x.t, i, tl, false, a)?))
        });
        put(&mut c, "delay to high", t.map(|t| rel(t.0, t1)), LIM_TIME);
        put(&mut c, "delay to low", t.map(|t| (t.1 - t0) / 1e-8), 0.5);
        let mut q = base(24.0);
        q.retain(|x| x.0 != "VEN");
        q.push(dc("VEN", 0.0, "en"));
        put(&mut c, "output off without enable", rig.op(&q).and_then(|p| p.v("o")).map(|v| v / vcc0), LIM_LEVEL);
    }
    Some(Made {
        equiv,
        checks: c,
        figs: vec![format!("input current {} with {} ohm", amp(il), n3(rs)), format!("high from {} V, low from {} V at SENSE", n3(th), n3(tl)), format!("delay {} ns and {} ns", n3(t1 * 1e9), n3(t0 * 1e9)), format!("supply current {}", amp(iq))],
        open: vec!["input filter"],
    })
}

/// The resistors at GAIN with their gain and their input resistance, from open down.
const GAINS: [(&str, &str, &str); 13] = [
    ("g_r1", "g_a1", "g_z1"), ("g_r2", "g_a2", "g_z2"), ("g_r3", "g_a3", "g_z3"), ("g_r4", "g_a4", "g_z4"), ("g_r5", "g_a5", "g_z5"), ("g_r6", "g_a6", "g_z6"), ("g_r7", "g_a7", "g_z7"),
    ("g_r8", "g_a8", "g_z8"), ("g_r9", "g_a9", "g_z9"), ("g_r10", "g_a10", "g_z10"), ("g_r11", "g_a11", "g_z11"), ("g_r12", "g_a12", "g_z12"), ("g_r13", "g_a13", "g_z13"),
];

fn line_driver(up: &[String], src: &Figs, f: &Figs) -> Option<Made> {
    let one = |n: &str| up.iter().position(|x| x == n);
    let n = up.len();
    let (gnd, vss, mute, vdd, gain) = (one("GND")?, one("VSS")?, one("MUTE_BAR")?, one("VDD")?, one("GAIN")?);
    let sides = [(one("-IN_L")?, one("OUT_L")?), (one("-IN_R")?, one("OUT_R")?)];
    let rows: Vec<(f64, f64, f64)> = GAINS.iter().map(|(x, y, z)| Some((src.get(x)?, src.get(y)?, src.get(z)?))).collect::<Option<_>>()?;
    let (vd, iq, il, gbw, sr) = (src.get("vin_nom")?, src.get("iq")?, src.get("i_lim")?, src.get("gbw")?, src.get("slew")?);
    let (vh, vl) = (src.get("voh_min")?, src.get("vol_neg")?);
    let mut u = Units::new(n);
    // the resistor at GAIN: 10 uA out of the pin, the voltage says which step
    let (r, a, z) = (u.node(), u.node(), u.node());
    u.source("i", "1e-5*limit(v(0,1)/0.1,0,1)".into(), &[vdd, gain]);
    u.res(gain, gnd, 1e9);
    u.source("v", "limit(v(2,1)/1e-5/1000,0,1000)".into(), &[r, gnd, gain]);
    // a step half-way in the logarithm between two rows: a sum of steps, from the open pin down
    let sum = |first: f64, val: &dyn Fn(usize) -> f64| {
        let mut e = format!("{first}");
        for k in 1..rows.len() {
            let edge = (rows[k - 1].0 * rows[k].0).sqrt() / 1000.0;
            let d = val(k) - val(k - 1);
            e.push_str(&format!("+{d}*limit(0.5+({edge}-v(2,1))*{},0,1)", 20.0 / edge));
        }
        e
    };
    u.source("v", sum(rows[0].1, &|k| rows[k].1), &[a, gnd, r]);
    u.source("v", sum(rows[0].2 / 1000.0, &|k| rows[k].2 / 1000.0), &[z, gnd, r]);
    // the charge pump: the negative supply follows the positive one
    u.source("v", "0-max(v(2,1),0)".into(), &[vss, gnd, vdd]);
    let m = u.level(mute, gnd, vdd, 0.55 * vd, 0.45 * vd, (0.0, 0.0));
    u.res(mute, gnd, 1e7);
    for (i, o) in sides {
        // an input resistance to a virtual ground, and one pole for the bandwidth at the gain
        u.source("i", "v(0,1)/(1000*max(v(2,1),0.1))".into(), &[i, gnd, z]);
        let p = u.node();
        let cap = 1e-9;
        let gm = 2.0 * std::f64::consts::PI * gbw * cap;
        u.source("i", format!("limit({gm}*(v(2,0)*v(3,0)*v(4,0)-v(1,0))/(1+abs(v(3,0))),-{0},{0})", sr * cap), &[gnd, p, i, a, m]);
        u.units.push(json!({ "type": "cap", "p": { "c": cap }, "pins": [p, gnd] }));
        u.res(p, gnd, 1e9);
        u.source("i", format!("limit((v(0,1)-limit(v(2,1),{vl},{vh}))/0.05,-{il},{il})"), &[o, gnd, p]);
    }
    u.source("i", format!("{iq}*limit(v(0,1),0,1)"), &[vdd, gnd]);
    let equiv = u.done();
    // from here on the figures the record is measured against
    let rows: Vec<(f64, f64, f64)> = GAINS.iter().map(|(x, y, z)| Some((f.get(x)?, f.get(y)?, f.get(z)?))).collect::<Option<_>>()?;
    let (vd, iq, il, gbw, sr) = (f.get("vin_nom")?, f.get("iq")?, f.get("i_lim")?, f.get("gbw")?, f.get("slew")?);
    let (vh, vl) = (f.get("voh_min")?, f.get("vol_neg")?);
    let mut on = vec![(gnd, "0"), (vss, "vss"), (mute, "mute"), (vdd, "vdd"), (gain, "gain")];
    on.extend([(sides[0].0, "i0"), (sides[0].1, "o0"), (sides[1].0, "i1"), (sides[1].1, "o1")]);
    let rig = Rig::new(&equiv, n, &on);
    let base = |r: f64, v: f64| vec![dc("VDD", vd, "vdd"), dc("VM", vd, "mute"), res("RG", r, "gain", "0"), dc("V0", v, "i0"), dc("V1", v, "i1"), res("L0", 1e4, "o0", "0"), res("L1", 1e4, "o1", "0")];
    let mut c = Checks::new();
    for (net, id) in [("o0", "V0"), ("o1", "V1")] {
        for (r, a, z) in &rows {
            let d = [0.05, -0.05].map(|v| rig.op(&base(*r, v)));
            put(&mut c, "gain", d[0].as_ref().zip(d[1].as_ref()).and_then(|(p, q)| Some((p.v(net)? - q.v(net)?) / 0.1)).map(|g| rel(g, *a)), 0.02);
            put(&mut c, "input resistance", d[0].as_ref().and_then(|p| p.i(id)).map(|i| rel(0.05 / i, *z)), LIM_FIG);
        }
        let of = |v: f64, more: &[super::ldo::El]| rig.op(&[base(rows[1].0, v), more.to_vec()].concat());
        put(&mut c, "highest output", of(-5.0, &[]).and_then(|p| p.v(net)).map(|v| at_least(v, vh)), LIM_FIG / 2.0);
        put(&mut c, "lowest output", of(5.0, &[]).and_then(|p| p.v(net)).map(|v| at_least(-v, -vl)), LIM_FIG / 2.0);
        put(&mut c, "current limit", of(-1.0, &[dc("VO", 0.0, net)]).and_then(|p| p.i("VO")).map(|i| rel(i.abs(), il)), LIM_ILIM);
        let mut e = base(rows[1].0, 1.0);
        e.retain(|x| x.0 != "VM");
        e.push(dc("VM", 0.0, "mute"));
        put(&mut c, "output muted", rig.op(&e).and_then(|p| p.v(net)), 0.01);
        // a 4 V step: the slope between 25 % and 75 %
        let mut e = base(rows[1].0, 0.0);
        e.retain(|x| x.0 != id);
        e.push(pulse(id, if id == "V0" { "i0" } else { "i1" }, 2.0, -2.0, 1e-6, 1e-9, 1.0));
        let s = rig.tran(&e, 6e-6, 5e-9).and_then(|x| {
            let o = wave(&x, net)?;
            Some(2.0 / (cross(&x.t, o, 1.0, true, 0.0)? - cross(&x.t, o, -1.0, true, 0.0)?))
        });
        put(&mut c, "slew rate", s.map(|s| rel(s, sr)), LIM_TIME);
        // 20 mV step at gain one: the time constant of a loop with this bandwidth
        let tau = 2.0 / (2.0 * std::f64::consts::PI * gbw);
        let mut e = base(rows[1].0, 0.0);
        e.retain(|x| x.0 != id);
        e.push(pulse(id, if id == "V0" { "i0" } else { "i1" }, 0.0, -0.02, 1e-6, 1e-10, 1.0));
        let t = rig.tran(&e, 1e-6 + 8.0 * tau, tau / 50.0).and_then(|x| cross(&x.t, wave(&x, net)?, 0.02 * (1.0 - (-1.0f64).exp()), true, 1e-6)).map(|t| t - 1e-6);
        put(&mut c, "unity gain bandwidth", t.map(|t| rel(t, tau)), LIM_TIME);
    }
    put(&mut c, "supply current", rig.op(&base(rows[1].0, 0.0)).and_then(|p| p.i("VDD")).map(|i| rel(i, iq)), LIM_IQ);
    put(&mut c, "negative supply", rig.op(&base(rows[1].0, 0.0)).and_then(|p| p.v("vss")).map(|v| rel(v, -vd)), LIM_TH);
    Some(Made {
        equiv,
        checks: c,
        figs: vec!["13 gains from the resistor at GAIN".into(), format!("output {} V to {} V", n3(vl), n3(vh)), format!("current limit {}", amp(il)), format!("bandwidth {} MHz", n3(gbw / 1e6)), format!("supply current {}", amp(iq))],
        open: vec!["charge pump ripple", "noise"],
    })
}

fn differential(up: &[String], src: &Figs, f: &Figs) -> Option<Made> {
    let one = |n: &str| up.iter().position(|x| x == n);
    let n = up.len();
    let (im, ip, op, om, vs, gnd, cm) = (one("VIN-")?, one("VIN+")?, one("VOUT+")?, one("VOUT-")?, one("VS+")?, one("GND")?, one("VOCM")?);
    let (g_db, rin, bw, sr, hi, lo, ro) = (src.get("gain_db")?, src.get("r_in")?, src.get("bw")?, src.get("slew")?, src.get("voh")?, src.get("vol")?, src.get("r_out")?);
    let (v0, iq, _) = (src.get("vin_nom")?, src.get("iq"), src.get("v_cm")?);
    let g = 10f64.powf(g_db / 20.0);
    let mut u = Units::new(n);
    u.res(ip, im, rin);
    for p in [ip, im] {
        u.res(p, cm, 1e6);
    }
    // the common-mode input rests at half the supply
    let half = u.node();
    u.source("v", "0.5*v(2,1)".into(), &[half, gnd, vs]);
    u.res(half, cm, 1e5);
    // one pole for the difference, limited in its slope
    let p = u.node();
    let cap = 1e-12;
    let gm = 2.0 * std::f64::consts::PI * bw * cap;
    u.source("i", format!("limit({gm}*({g}*v(2,3)-v(1,0)),-{0},{0})", sr * cap), &[gnd, p, ip, im]);
    u.units.push(json!({ "type": "cap", "p": { "c": cap }, "pins": [p, gnd] }));
    u.res(p, gnd, 1e9);
    // the load of the table, 400 ohm across, takes part of the gain at the output resistance
    let k = 1.0 + ro / 200.0;
    for (o, s) in [(op, 0.5), (om, -0.5)] {
        let q = u.node();
        u.source("v", format!("limit(v(2,1)+{}*v(3,1),{lo},max({lo},v(4,1)-{}))", s * k, v0 - hi), &[q, gnd, cm, p, vs]);
        u.res(q, o, ro);
    }
    if let Some(q) = iq {
        u.source("i", format!("{q}*limit(v(0,1),0,1)"), &[vs, gnd]);
    }
    let equiv = u.done();
    // from here on the figures the record is measured against
    let (g_db, rin, bw, sr, hi, lo, _) = (f.get("gain_db")?, f.get("r_in")?, f.get("bw")?, f.get("slew")?, f.get("voh")?, f.get("vol")?, f.get("r_out")?);
    let (v0, iq, vcm) = (f.get("vin_nom")?, f.get("iq"), f.get("v_cm")?);
    let g = 10f64.powf(g_db / 20.0);
    let rig = Rig::new(&equiv, n, &[(im, "im"), (ip, "ip"), (op, "op"), (om, "om"), (vs, "vs"), (gnd, "0"), (cm, "cm")]);
    let base = |d: f64| vec![dc("VS", v0, "vs"), dc("VCM", vcm, "cm"), dc("VP", vcm + 0.5 * d, "ip"), dc("VM", vcm - 0.5 * d, "im"), res("RL", 400.0, "op", "om")];
    let diff = |d: f64| rig.op(&base(d)).and_then(|p| Some(p.v("op")? - p.v("om")?));
    let mut c = Checks::new();
    put(&mut c, "gain", diff(0.1).zip(diff(-0.1)).map(|(a, b)| rel((a - b) / 0.2, g)), 0.02);
    put(&mut c, "input resistance", rig.op(&base(0.2)).and_then(|p| p.i("VP")).map(|i| rel(0.2 / i, rin)), LIM_FIG);
    put(&mut c, "output common mode", rig.op(&base(0.0)).and_then(|p| Some(0.5 * (p.v("op")? + p.v("om")?))).map(|v| rel(v, vcm)), LIM_TH);
    let end = |d: f64, net: &str| {
        let mut e = base(d);
        e.retain(|x| x.0 != "RL");
        e.extend([res("R1", 200.0, "op", "mid"), res("R2", 200.0, "om", "mid"), dc("VMID", 0.5 * v0, "mid")]);
        rig.op(&e).and_then(|p| p.v(net))
    };
    put(&mut c, "highest output", end(4.0, "op").map(|v| rel(v, hi)), LIM_FIG / 2.0);
    put(&mut c, "lowest output", end(4.0, "om").map(|v| rel(v, lo)), LIM_FIG / 2.0);
    // 10 mV step: the time constant; 2 V step at the output: the slope
    let step = |a: f64, tr: f64, stop: f64, dt: f64| {
        let mut e = base(0.0);
        e.retain(|x| x.0 != "VP");
        e.push(pulse("VP", "ip", vcm - 0.5 * a, vcm + 0.5 * a, 1e-9, tr, 1.0));
        rig.tran(&e, stop, dt).and_then(|x| Some((x.t.clone(), wave(&x, "op")?.iter().zip(wave(&x, "om")?).map(|(a, b)| a - b).collect::<Vec<f64>>())))
    };
    let tau = 1.0 / (2.0 * std::f64::consts::PI * bw);
    let t = step(0.01, 1e-13, 1e-9 + 10.0 * tau, tau / 40.0).and_then(|(t, y)| cross(&t, &y, 0.01 * g * (0.5 - (-1.0f64).exp()), true, 1e-9)).map(|t| t - 1e-9);
    put(&mut c, "bandwidth", t.map(|t| rel(t, tau)), LIM_TIME);
    let s = step(2.0 / g, 1e-12, 4e-9, 2e-12).and_then(|(t, y)| Some(1.0 / (cross(&t, &y, 0.5, true, 1e-9)? - cross(&t, &y, -0.5, true, 1e-9)?)));
    put(&mut c, "slew rate", s.map(|s| rel(s, sr)), 2.0 * LIM_TIME);
    if let Some(q) = iq {
        put(&mut c, "supply current", rig.op(&base(0.0)).and_then(|p| p.i("VS")).map(|i| rel(i, q)), LIM_IQ);
    }
    Some(Made {
        equiv,
        checks: c,
        figs: vec![format!("gain {} dB", n3(g_db)), format!("bandwidth {} GHz", n3(bw / 1e9)), format!("slew rate {} V/us", n3(sr / 1e6)), format!("input {} ohm", n3(rin)), format!("outputs {} V to {} V", n3(lo), n3(hi))],
        open: vec!["distortion", "noise"],
    })
}

fn supply_filter(up: &[String], src: &Figs, f: &Figs) -> Option<Made> {
    let one = |n: &str| up.iter().position(|x| x == n);
    let n = up.len();
    let (en, gnd, nr, out, sns, vin) = (one("EN")?, one("GND")?, one("NR")?, one("OUT")?, one("SENSE")?, one("VIN")?);
    let (dv, rnr, lr, il, iq, ps, _, ven, _) = (src.get("v_drop")?, src.get("r_nr")?, src.get("r_load")?, src.get("ilim_min")?, src.get("iq")?, src.get("psrr_db")?, src.get("psrr_f")?, src.get("ven_min")?, src.get("vin_nom")?);
    let mut u = Units::new(n);
    // the drop: a current through the internal resistor at NR
    u.res(vin, nr, rnr);
    u.source("i", format!("{}*limit(v(0,1),0,1)", dv / rnr), &[nr, gnd]);
    let a = u.node();
    u.source("v", "v(2,1)-v(3,1)+1".into(), &[a, gnd, sns, nr]);
    u.res(sns, gnd, 1e9);
    u.units.insert(0, json!({ "type": "ldo", "variant": "adj5", "p": { "vref": 1, "gm": 1.0 / lr, "ilim": il / INSIDE, "vdo": 0.15, "iq": iq - dv / rnr, "ven_on": INSIDE * ven, "psrr_db": ps, "psrr_fc": 100, "ren": 1e9, "rdis": 1e8 }, "pins": [en, vin, gnd, out, a] }));
    let equiv = u.done();
    // from here on the figures the record is measured against
    let (dv, _, lr, il, iq, ps, pf, ven, v0) = (f.get("v_drop")?, f.get("r_nr")?, f.get("r_load")?, f.get("ilim_min")?, f.get("iq")?, f.get("psrr_db")?, f.get("psrr_f")?, f.get("ven_min")?, f.get("vin_nom")?);
    let rig = Rig::new(&equiv, n, &[(en, "en"), (gnd, "0"), (nr, "nr"), (out, "out"), (sns, "out"), (vin, "in")]);
    let base = |v: f64, e: f64, i: f64| vec![dc("VIN", v, "in"), dc("VEN", e, "en"), into("IL", -i, "out")];
    let vo = |v: f64, e: f64, i: f64| rig.op(&base(v, e, i)).and_then(|p| p.v("out"));
    let mut c = Checks::new();
    for v in [v0, 0.6 * v0] {
        put(&mut c, "voltage drop", vo(v, v, 0.01).map(|x| rel(v - x, dv)), 0.05);
    }
    put(&mut c, "load regulation", vo(v0, v0, 0.01).zip(vo(v0, v0, 1.0)).map(|(a, b)| (a - b - 0.99 * lr) / v0), 0.002);
    put(&mut c, "current limit", rig.op(&[base(v0, v0, 0.0), vec![dc("VO", 0.85 * (v0 - dv), "out")]].concat()).and_then(|p| p.i("VO")).map(|i| at_least(i.abs(), il)), LIM_BOUND);
    put(&mut c, "ground current", rig.op(&base(v0, v0, 0.0)).and_then(|p| p.i("VIN")).map(|i| rel(i, iq)), LIM_IQ);
    let ok = vo(v0, ven, 0.01).is_some_and(|v| v > 0.5 * v0) && vo(v0, 0.0, 0.0).is_some_and(|v| v < 0.1 * v0);
    put(&mut c, "enable level", Some(if ok { 0.05 } else { 1.0 }), LIM_LEVEL);
    // 1 uF at NR takes the ripple off the reference
    let els = [base(v0, v0, 0.5), vec![("CN", "cap", json!({ "c": 1e-6 }), vec!["nr", "0"])]].concat();
    let db = super::ldo::bench_circuit(&equiv, &rig.nets, &els).and_then(|x| bs_engine::analysis::ac(&x, "VIN", pf, 1.1 * pf, 10).ok()).and_then(|a| a.series.iter().find(|s| s.name.eq_ignore_ascii_case("V(out)")).map(|s| s.mag_db[0]));
    put(&mut c, "ripple rejection", db.map(|m| (-m - ps) / 10.0), 0.3);
    Some(Made { equiv, checks: c, figs: vec![format!("output {} under the input", mv(dv)), format!("ripple rejection {} dB at {} kHz", n3(ps), n3(pf / 1e3)), format!("current limit {} or more", amp(il)), format!("ground current {}", amp(iq))], open: vec!["undervoltage lockout"] })
}

fn led_module(up: &[String], src: &Figs, f: &Figs) -> Option<Made> {
    let one = |n: &str| up.iter().position(|x| x == n);
    let n = up.len();
    let (dim, gnd, adj, a, b, neg, vref) = (one("DIM")?, one("GND")?, one("IADJ")?, one("LED+_0")?, one("LED+_1")?, one("LED-")?, one("VREF")?);
    let (il, ra, ia, iq, on, hy) = (src.get("i_led")?, src.get("r_adj")?, src.get("i_adj")?, src.get("iq")?, src.get("dim_on")?, src.get("dim_hys")?);
    let mut u = Units::new(n);
    // the LED current follows the current out of VREF: through 3 kohm inside into IADJ, and through the resistor outside
    let rint = ra * ia / (il - ia);
    let m = u.node();
    u.source("v", "1".into(), &[m, gnd]);
    u.res(m, vref, 1.0);
    u.res(vref, adj, rint - 1.0);
    u.res(adj, gnd, 1e9);
    let five = u.node();
    u.source("v", "5".into(), &[five, gnd]);
    u.res(dim, five, 1e6);
    let d = u.level(dim, gnd, five, on, on - hy, (0.0, 0.0));
    // the current into LED-, and what the inductor gives back to the input: the input feeds the power of the LEDs
    u.source("i", format!("{}*v(2,3)*v(4,1)*limit(v(0,1)/0.3,0,1)", il * rint), &[neg, gnd, m, vref, d]);
    u.source("i", format!("{}*v(2,3)*v(4,0)*limit(v(5,0)/0.3,0,1)*limit(v(5,0)/max(v(1,0),1),0,1)", il * rint), &[gnd, a, m, vref, d, neg]);
    u.source("i", format!("{iq}*limit(v(0,1),0,1)"), &[a, gnd]);
    u.res(a, b, 1e-3);
    for (k, p) in up.iter().enumerate() {
        if p == "EP" {
            u.res(k, gnd, 1e-3);
        }
    }
    let equiv = u.done();
    let (il, ra, ia, rv2, iv2, iq, on, hy, v0b, vlb) = (f.get("i_led")?, f.get("r_adj")?, f.get("i_adj")?, f.get("r_vref")?, f.get("i_vref")?, f.get("iq")?, f.get("dim_on")?, f.get("dim_hys")?, f.get("vin_nom")?, f.get("v_led")?);
    let rig = Rig::new(&equiv, n, &[(dim, "dim"), (gnd, "0"), (adj, "adj"), (a, "in"), (b, "in"), (neg, "neg"), (vref, "vref")]);
    let base = |ra: f64, rv: f64, dim: f64, vl: f64| vec![dc("VIN", v0b, "in"), res("RA", ra, "adj", "0"), res("RV", rv, "vref", "0"), dc("VDIM", dim, "dim"), ("VL", "vdc", json!({ "v": vl }), vec!["in", "neg"])];
    let led = |ra: f64, rv: f64, dim: f64| rig.op(&base(ra, rv, dim, vlb)).and_then(|p| p.i("VL")).map(|x| -x);
    let mut c = Checks::new();
    put(&mut c, "LED current", led(1e-3, 1e9, 3.0).map(|i| rel(i, il)), 0.03);
    put(&mut c, "LED current with a resistor at IADJ", led(ra, 1e9, 3.0).map(|i| rel(i, ia)), 0.03);
    put(&mut c, "LED current with a resistor at VREF", led(1e-3, rv2, 3.0).map(|i| rel(i, iv2)), 0.03);
    put(&mut c, "input current when off", rig.op(&base(1e-3, 1e9, 0.0, 0.0)).and_then(|p| p.i("VIN")).map(|i| rel(i, iq)), LIM_IQ);
    let p = rig.op(&base(1e-3, 1e9, 3.0, vlb)).and_then(|p| Some(((p.i("VIN")? - iq) * v0b, -p.i("VL")? * vlb)));
    put(&mut c, "input power against LED power", p.map(|(a, b)| rel(a, b)), 0.05);
    // on just over the threshold, off under the lower one
    let lit = |v: f64| led(1e-3, 1e9, v).map(|i| i > 0.5 * il);
    let ok = lit(1.02 * on) == Some(true) && lit(0.98 * (on - hy)) == Some(false);
    put(&mut c, "dimming threshold", Some(if ok { 0.01 } else { 1.0 }), 0.02);
    Some(Made { equiv, checks: c, figs: vec![format!("LED current {}", amp(il)), format!("{} with {} ohm at IADJ", amp(ia), n3(ra)), format!("{} with {} kOhm at VREF", amp(iv2), n3(rv2 / 1e3)), format!("dimming over {} V", n3(on))], open: vec!["conversion loss", "switching ripple"] })
}

pub(super) fn fit_small(job: &EquivJob, pins: &[String], f: &PartFacts) -> Option<EquivOut> {
    let up = upins(pins);
    let g = Figs { f, used: Default::default() };
    let m = [window, detector, isolated_input, line_driver, differential, supply_filter, led_module].iter().find_map(|k| k(&up, &g, &g))?;
    let used = g.used.into_inner();
    let mut user = HowText::datasheet(&job.mpn, &f.doc, &f.pages(&used));
    for t in &m.figs {
        user.figure(t.clone());
    }
    for t in &m.open {
        user.not_modelled(*t);
    }
    let detail = format!("built from datasheet values ({}): {}; not modelled: {}{}", doc_text(f, &used), m.figs.join("; "), if m.open.is_empty() { "nothing named".to_string() } else { m.open.join(", ") }, missing_text(&f.missing));
    Some(make(job, "datasheet-small", m.equiv, &m.checks, user, detail, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The parts of the figures file, each built from one wrong figure and measured against the right ones.
    #[test]
    fn a_planted_error_is_out_of_limit() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/model-index/encrypted_figures.json");
        let j: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let wrong = [
            ("vth", 1.05), ("hys", 1.5), ("iq", 2.0), ("vol_max", 2.0), ("tpd_hl", 3.0), ("tpd_lh", 1.5), ("r_dly", 1.5), ("k_cd", 0.7), ("vol", 1.3), ("i_cd", 1.4), ("i_in", 1.2), ("vih", 1.1), ("vil", 0.9), ("i_lim", 1.4), ("gbw", 0.6), ("slew", 0.6),
            ("voh_min", 0.8), ("g_a7", 1.1), ("g_z7", 1.3), ("gain_db", 1.1), ("r_in", 1.3), ("bw", 0.7), ("voh", 0.8), ("v_drop", 1.2), ("ilim_min", 0.7), ("psrr_db", 0.8), ("r_load", 500.0), ("i_led", 1.1), ("i_adj", 0.9), ("dim_on", 1.3),
        ];
        let mut n = 0;
        for g in j["groups"].as_array().unwrap().iter().filter(|g| g["family"] == "small") {
            for (id, p) in g["parts"].as_object().unwrap() {
                let up: Vec<String> = p["pins"].as_str().unwrap().split(' ').map(|s| s.to_uppercase()).collect();
                let right = facts().get(id).unwrap();
                let checks = |b: &PartFacts| {
                    let of = |f| Figs { f, used: Default::default() };
                    let (b, f) = (of(b), of(right));
                    [window, detector, isolated_input, line_driver, differential, supply_filter, led_module].iter().find_map(|k| k(&up, &b, &f)).unwrap().checks
                };
                let c = checks(right);
                assert!(c.iter().all(|x| x.1 <= x.2), "{}: {:?}", p["mpn"], c.iter().filter(|x| x.1 > x.2).collect::<Vec<_>>());
                for (k, m) in wrong {
                    let Some(v) = right.v(k) else { continue };
                    let mut b = right.clone();
                    b.values.insert(k.into(), v * m);
                    assert!(checks(&b).iter().any(|x| x.1 > x.2), "{} {k}", p["mpn"]);
                    n += 1;
                }
            }
        }
        assert!(n >= 30, "{n} planted");
    }
}
