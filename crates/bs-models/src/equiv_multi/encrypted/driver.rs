//! Gate drivers the `gatedrv` block alone cannot stand for, built from datasheet values: two outputs with inputs of either
//! sense, a split output, one input with a dead time set by a resistor, and a three-level input.
//!
//! Each output is its own chain in a `multi`: a source that makes the logic level from the input pins, a `gatedrv` `low` block for
//! the thresholds, the lockout and the two delays, and an output stage that is a resistance up to a peak current. A resistor at the
//! dead-time pin charges a capacitor before the turn-on delay. Every figure is measured on the finished record in the live
//! engine ([`bench`]).

use super::bench::{at, cross, dc, into, pulse, put, ramp, res, wave, Checks, Rig};
use super::ldo::El;
use super::*;

const LIM_RES: f64 = 0.10;
/// A level the datasheet gives only as a limit is met or not.
const LIM_LEVEL: f64 = 0.10;

/// One output: supply and return pins, output pins, and how its inputs make it high.
#[derive(Clone, Debug)]
struct Out {
    top: usize,
    low: usize,
    src: usize,
    snk: usize,
    /// (pin, true where a high level turns the output off)
    ins: Vec<(usize, bool)>,
    /// the level of the three-level input: high above the upper threshold, or low under the lower one
    tri: Option<bool>,
}

#[derive(Clone, Debug)]
struct Roles {
    n: usize,
    vdd: usize,
    /// ground of the logic
    gnd: usize,
    /// further ground pins
    more: Vec<usize>,
    outs: Vec<Out>,
    /// enable or shutdown pin, high for operation
    en: Option<usize>,
    /// boot pin and switch node
    hb: Option<(usize, usize)>,
    rdt: Option<usize>,
}

fn roles(up: &[String], f: &PartFacts) -> Option<Roles> {
    let one = |names: &[&str]| names.iter().find_map(|a| up.iter().position(|n| n == a));
    let vdd = one(&["VDD", "VCC"])?;
    let vee = one(&["VEE", "VSS", "GND"])?;
    let gnd = one(&["IN_REF"]).unwrap_or(vee);
    let more = up.iter().enumerate().filter(|(k, n)| ["PWRPAD", "VEE", "VSS"].contains(&n.as_str()) && *k != gnd).map(|(k, _)| k).collect();
    let single = |src, snk, ins| Out { top: vdd, low: vee, src, snk, ins, tri: None };
    let mut r = Roles { n: up.len(), vdd, gnd, more, outs: vec![], en: one(&["NSHDN", "EN"]), hb: None, rdt: one(&["RDT", "RT"]) };
    let inv = |k: &str| f.v(k).is_some_and(|x| x > 0.5);
    if let (Some(a), Some(b), Some(oa), Some(ob)) = (one(&["IN_A", "VINA"]), one(&["IN_B", "VINB"]), one(&["OUT_A", "VOUTA"]), one(&["OUT_B", "VOUTB"])) {
        r.outs = vec![single(oa, oa, vec![(a, inv("inv_a"))]), single(ob, ob, vec![(b, inv("inv_b"))])];
    } else if let (Some(i), Some(b), Some(p), Some(n)) = (one(&["IN"]), one(&["INB"]), one(&["P_OUT"]), one(&["N_OUT"])) {
        r.outs = vec![single(p, n, vec![(i, false), (b, true)])];
    } else {
        let (ho, lo) = (one(&["HO", "DRVH"])?, one(&["LO", "DRVL"])?);
        let (hb, hs) = (one(&["HB", "BST"])?, one(&["HS", "SW"])?);
        let i = one(&["IN", "PWM"])?;
        let tri = up[i] == "PWM";
        r.hb = Some((hb, hs));
        r.outs = vec![Out { top: hb, low: hs, src: ho, snk: ho, ins: vec![(i, false)], tri: tri.then_some(true) }, Out { top: vdd, low: vee, src: lo, snk: lo, ins: vec![(i, true)], tri: tri.then_some(false) }];
    }
    Some(r)
}

/// SI units.
#[derive(Clone, Debug, Default)]
struct Want {
    vdd: f64,
    /// thresholds up and down where they are typical values
    vth: Option<(f64, f64)>,
    /// least high level, largest low level
    level: Option<(f64, f64)>,
    hys: Option<f64>,
    /// (lower, upper) end of the open band of a three-level input
    open: Option<(f64, f64)>,
    /// source and sink resistance, peak currents: high side or only output first
    r: [(Option<f64>, Option<f64>); 2],
    pk: [(Option<f64>, Option<f64>); 2],
    /// delays on and off, per output
    td: [(Option<f64>, Option<f64>); 2],
    /// from one output off to the other on: before the high side, before the low side
    dt: [Option<f64>; 2],
    /// (resistor, turn-on delay or none, dead time) for a dead-time pin
    rdt: Vec<(f64, Option<f64>, f64)>,
    uvlo: Option<(f64, f64)>,
    hb_uvlo: Option<(f64, f64)>,
    /// supply current with every output low, and what each high output adds
    iq: Option<f64>,
    iq_ch: Option<f64>,
    iq_off: Option<f64>,
    en: Option<(f64, f64)>,
    /// (current, voltage) from VDD to the boot pin
    boot: Vec<(f64, f64)>,
}

fn bench(equiv: &Value, r: &Roles, w: &Want) -> Checks {
    let mut on = vec![(r.vdd, "vdd"), (r.gnd, "0")];
    on.extend(r.more.iter().map(|&k| (k, "0")));
    let two = r.hb.is_some();
    // input nets: a pair of outputs from one input, or an input per output; an inverting extra input rests at ground
    let mut inputs: Vec<(usize, &str)> = Vec::new();
    for (o, n) in r.outs.iter().zip(["i0", "i1"]) {
        inputs.push((o.ins[0].0, if two { "i0" } else { n }));
        for x in &o.ins[1..] {
            inputs.push((x.0, "0"));
        }
    }
    on.extend(inputs);
    for (o, n) in r.outs.iter().zip(["o0", "o1"]) {
        on.extend([(o.src, n), (o.snk, n)]);
    }
    if let Some((hb, hs)) = r.hb {
        on.extend([(hb, "hb"), (hs, "0")]);
    }
    if let Some(k) = r.en {
        on.push((k, "en"));
    }
    if let Some(k) = r.rdt {
        on.push((k, "rdt"));
    }
    let rig = Rig::new(equiv, r.n, &on);
    let (hi, lo) = (w.vdd.min(5.0), 0.0);
    let r0 = w.rdt.first().map_or(1e5, |x| x.0);
    let base = |vdd: f64, rd: f64| -> Vec<El> { vec![dc("VDD", vdd, "vdd"), dc("VHB", w.vdd, "hb"), dc("VEN", hi, "en"), res("RDT", rd, "rdt", "0")] };
    // the input level that makes output k high, or low
    let lev = |k: usize, high: bool| if r.outs[k].ins[0].1 != high { hi } else { lo };
    let nets = ["i0", "i1"];
    let onet = ["o0", "o1"];
    let inet = |k: usize| if two { "i0" } else { nets[k] };
    let rest = |k: usize| -> Vec<El> { if two || r.outs.len() == 1 { vec![] } else { vec![dc("VO", lev(1 - k, false), nets[1 - k])] } };
    let mut c = Checks::new();
    let still = |k: usize, high: bool, more: &[El]| {
        let mut e = base(w.vdd, r0);
        e.extend(rest(k));
        e.push(dc("VI", lev(k, high), inet(k)));
        e.extend_from_slice(more);
        rig.op(&e)
    };
    let side = |k: usize| if two && k == 1 { 1 } else { 0 };
    for k in 0..r.outs.len() {
        let (rs, rk) = w.r[side(k)];
        let i = 0.05;
        let of = |high: bool, i: f64| still(k, high, &[into("IT", i, onet[k])]).and_then(|p| p.v(onet[k]));
        if let Some(x) = rs {
            put(&mut c, "source resistance", of(true, -i).map(|v| rel((w.vdd - v) / i, x)), LIM_RES);
        }
        if let Some(x) = rk {
            put(&mut c, "sink resistance", of(false, i).map(|v| rel(v / i, x)), LIM_RES);
        }
        let (ps, pk) = w.pk[side(k)];
        for (x, high, name) in [(ps, true, "peak source current"), (pk, false, "peak sink current")] {
            if let Some(x) = x {
                // the output held at the other rail
                put(&mut c, name, still(k, high, &[dc("VH", if high { 0.0 } else { w.vdd }, onet[k])]).and_then(|p| p.i("VH")).map(|i| rel(i.abs(), x)), LIM_DRIVE);
            }
        }
        // ---- the input, slowly up and down
        let t = 1e-3;
        let mut e = base(w.vdd, r0);
        e.extend(rest(k));
        e.push(ramp("VI", inet(k), 0.0, hi, t));
        let flip = rig.tran(&e, 2.01 * t, t / 4000.0).and_then(|x| {
            let (v, o) = (wave(&x, inet(k))?, wave(&x, onet[k])?);
            let first = !r.outs[k].ins[0].1;
            let a = cross(&x.t, o, 0.5 * w.vdd, first, 0.0)?;
            let b = cross(&x.t, o, 0.5 * w.vdd, !first, a)?;
            Some((at(&x.t, v, a)?, at(&x.t, v, b)?))
        });
        if let Some((u, d)) = w.vth {
            put(&mut c, "input threshold up", flip.map(|g| rel(g.0, u)), LIM_VTH);
            put(&mut c, "input threshold down", flip.map(|g| rel(g.1, d)), LIM_VTH);
        }
        if let Some((h, l)) = w.level {
            // a three-level input: the high output from the high level, the low output from the low level
            let ok = flip.is_some_and(|g| match r.outs[k].tri {
                Some(true) => g.0 <= h && g.1 >= w.open.map_or(l, |o| o.1),
                Some(false) => g.1 >= l && g.0 <= w.open.map_or(h, |o| o.0),
                None => g.0 <= h && g.1 >= l,
            });
            put(&mut c, "input levels", Some(if ok { 0.05 } else { 1.0 }), LIM_LEVEL);
        }
        if let Some(x) = w.hys {
            put(&mut c, "input hysteresis", flip.map(|g| rel((g.0 - g.1).abs(), x)), LIM_HYS);
        }
        // ---- the delays
        let edge = |rd: f64| {
            let mut e = base(w.vdd, rd);
            e.extend(rest(k));
            let (a, b) = (lev(k, false), lev(k, true));
            let long = 20.0 * w.td[side(k)].0.unwrap_or(5e-8) + 2e-6;
            e.push(pulse("VI", inet(k), a, b, 1e-6, 1e-9, long));
            let x = rig.tran(&e, 2.0 * long + 1e-6, 1e-9)?;
            let (i, o) = (wave(&x, inet(k))?, wave(&x, onet[k])?);
            let (i0, i1) = (cross(&x.t, i, 0.5 * hi, b > a, 0.0)?, cross(&x.t, i, 0.5 * hi, b < a, 1.1e-6)?);
            let (o0, o1) = (cross(&x.t, o, 0.5 * w.vdd, true, i0)?, cross(&x.t, o, 0.5 * w.vdd, false, i1)?);
            // the other output of a pair: off after the first edge, on after the second
            let q = if two { wave(&x, onet[1 - k]).and_then(|q| Some(o0 - cross(&x.t, q, 0.5 * w.vdd, false, i0)?)) } else { None };
            Some((o0 - i0, o1 - i1, q))
        };
        if w.rdt.is_empty() {
            let got = edge(r0);
            if let Some(x) = w.td[side(k)].0 {
                put(&mut c, "turn-on delay", got.map(|g| rel(g.0, x)), LIM_TPD);
            }
            if let Some(x) = w.td[side(k)].1 {
                put(&mut c, "turn-off delay", got.map(|g| rel(g.1, x)), LIM_TPD);
            }
            if let Some(x) = w.dt[k] {
                put(&mut c, "dead time", got.and_then(|g| g.2).map(|g| rel(g, x)), LIM_DEAD);
            }
        }
        for &(rd, on, dt) in &w.rdt {
            let got = edge(rd);
            if let Some(x) = on {
                put(&mut c, "turn-on delay", got.map(|g| rel(g.0, x)), LIM_TPD);
            }
            if let Some(x) = w.td[side(k)].1 {
                put(&mut c, "turn-off delay", got.map(|g| rel(g.1, x)), LIM_TPD);
            }
            put(&mut c, "dead time", got.and_then(|g| g.2).map(|g| rel(g, dt)), LIM_DEAD);
        }
        // ---- the lockouts, on the output that needs the supply
        let supplies = [(w.uvlo, "VDD", "vdd", ["VDD lockout up", "VDD lockout down"]), (w.hb_uvlo.filter(|_| k == 0), "VHB", "hb", ["HB lockout up", "HB lockout down"])];
        for (x, id, net, names) in supplies {
            let Some((u, d)) = x else { continue };
            let t = 1e-3;
            let mut e = base(w.vdd, r0);
            e.retain(|q| q.0 != id);
            e.extend(rest(k));
            e.push(dc("VI", lev(k, true).min(w.vdd), inet(k)));
            e.push(ramp(id, net, 0.6 * d, 1.3 * u, t));
            let got = rig.tran(&e, 2.01 * t, t / 4000.0).and_then(|x| {
                let (v, o) = (wave(&x, net)?, wave(&x, onet[k])?);
                let a = cross(&x.t, o, 0.5 * d, true, 0.0)?;
                let b = cross(&x.t, o, 0.5 * d, false, a)?;
                Some((at(&x.t, v, a)?, at(&x.t, v, b)?))
            });
            put(&mut c, names[0], got.map(|g| rel(g.0, u)), LIM_UVLO);
            put(&mut c, names[1], got.map(|g| rel(g.1, d)), 2.0 * LIM_UVLO);
        }
    }
    // ---- supply current, enable, boot
    let idd = |high: bool, more: &[El], en: f64| {
        let mut e = base(w.vdd, r0);
        e.retain(|x| x.0 != "VEN");
        e.push(dc("VEN", en, "en"));
        e.push(dc("VI", lev(0, high), inet(0)));
        if !two && r.outs.len() > 1 {
            e.push(dc("VO", lev(1, high), nets[1]));
        }
        e.extend_from_slice(more);
        rig.op(&e).and_then(|p| p.i("VDD"))
    };
    if let Some(q) = w.iq {
        put(&mut c, "supply current", idd(false, &[], hi).map(|i| rel(i, q)), LIM_IQ);
        if let Some(x) = w.iq_ch {
            put(&mut c, "supply current, outputs high", idd(true, &[], hi).map(|i| rel(i, q + r.outs.len() as f64 * x)), LIM_IQ);
        }
    }
    if let Some(q) = w.iq_off {
        put(&mut c, "shutdown current", idd(false, &[], 0.0).map(|i| rel(i, q)), LIM_IQ);
    }
    if let (Some((u, d)), Some(_)) = (w.en, r.en) {
        let t = 1e-3;
        let mut e = base(w.vdd, r0);
        e.retain(|x| x.0 != "VEN");
        e.extend(rest(0));
        e.extend([dc("VI", lev(0, true), inet(0)), ramp("VEN", "en", 0.0, hi, t)]);
        let got = rig.tran(&e, 2.01 * t, t / 4000.0).and_then(|x| {
            let (v, o) = (wave(&x, "en")?, wave(&x, "o0")?);
            let a = cross(&x.t, o, 0.5 * w.vdd, true, 0.0)?;
            let b = cross(&x.t, o, 0.5 * w.vdd, false, a)?;
            Some((at(&x.t, v, a)?, at(&x.t, v, b)?))
        });
        put(&mut c, "enable threshold up", got.map(|g| rel(g.0, u)), LIM_VTH);
        put(&mut c, "enable threshold down", got.map(|g| rel(g.1, d)), LIM_VTH);
    }
    for &(i, v) in &w.boot {
        let mut e = base(w.vdd, r0);
        e.retain(|x| x.0 != "VHB");
        e.extend([dc("VI", lev(0, false), inet(0)), into("IB", -i, "hb")]);
        put(&mut c, "boot voltage drop", rig.op(&e).and_then(|p| p.v("hb")).map(|x| rel(w.vdd - x, v)), LIM_VF);
    }
    c
}

/// Figures: `vdd_test`; `vth` and `vhys`, or `lvl_hi`, `lvl_lo` and `vhys`; `open_lo`, `open_hi`; `r_hi`, `r_lo`, `pk_hi`, `pk_lo`, `td_on`, `td_off`
/// (with `_l` for the low side of a pair); `dt_h`, `dt_l`; `rdt1`, `td_r1`, `dt_r1` and the same with 2; `vdd_uvlo`, `vdd_hys`, `vb_uvlo`,
/// `vb_hys`; `iq`, `iq_ch`, `iq_sd`; `en_hi`, `en_hys`; `boot_i`, `boot_v`, `boot_i2`, `boot_v2`; `inv_a`, `inv_b`.
pub(super) fn fit_driver(job: &EquivJob, pins: &[String], f: &PartFacts) -> Option<EquivOut> {
    let up = upins(pins);
    let r = roles(&up, f)?;
    let mut used: Vec<&'static str> = Vec::new();
    let mut v = |k: &'static str| {
        let x = f.v(k);
        if x.is_some() && !used.contains(&k) {
            used.push(k);
        }
        x
    };
    let vdd = v("vdd_test")?;
    let hys = v("vhys");
    let vth = v("vth").map(|a| (a, a - hys.unwrap_or(0.0)));
    let level = v("lvl_hi").zip(v("lvl_lo"));
    let pair = |a: (Option<f64>, Option<f64>), b: (Option<f64>, Option<f64>)| [a, (b.0.or(a.0), b.1.or(a.1))];
    let w = Want {
        vdd,
        vth,
        level,
        hys: hys.filter(|_| vth.is_none()),
        open: v("open_lo").zip(v("open_hi")),
        r: pair((v("r_hi"), v("r_lo")), (v("r_hi_l"), v("r_lo_l"))),
        pk: pair((v("pk_hi"), v("pk_lo")), (v("pk_hi_l"), v("pk_lo_l"))),
        td: pair((v("td_on"), v("td_off")), (v("td_on_l"), v("td_off_l"))),
        dt: [v("dt_h"), v("dt_l")],
        rdt: [(v("rdt1"), v("td_r1"), v("dt_r1")), (v("rdt2"), v("td_r2"), v("dt_r2"))].into_iter().filter_map(|(a, b, c)| Some((a?, b, c?))).collect(),
        uvlo: v("vdd_uvlo").zip(v("vdd_hys")).map(|(a, h)| (a, a - h)),
        hb_uvlo: v("vb_uvlo").zip(v("vb_hys")).map(|(a, h)| (a, a - h)),
        iq: v("iq"),
        iq_ch: v("iq_ch"),
        iq_off: v("iq_sd"),
        en: v("en_hi").zip(v("en_hys")).map(|(a, h)| (a, a - h)),
        boot: [(v("boot_i"), v("boot_v")), (v("boot_i2"), v("boot_v2"))].into_iter().filter_map(|(a, b)| a.zip(b)).collect(),
    };
    let gnd = r.gnd;
    let mut nodes = r.n;
    let mut node = || {
        nodes += 1;
        nodes - 1
    };
    let mut units: Vec<Value> = Vec::new();
    let src = |a: usize, b: usize, expr: String, more: &[usize]| {
        let mut p = vec![a, b];
        p.extend_from_slice(more);
        json!({ "type": "bsrc", "p": { "out": "v", "expr": expr }, "pins": p })
    };
    let cur = |a: usize, b: usize, expr: String, more: &[usize]| {
        let mut p = vec![a, b];
        p.extend_from_slice(more);
        json!({ "type": "bsrc", "p": { "out": "i", "expr": expr }, "pins": p })
    };
    let load = |a: usize, b: usize, ohm: f64| json!({ "type": "res", "p": { "r": ohm }, "pins": [a, b] });
    // the levels the block switches at: typical thresholds, or the middle between the limits
    let h = hys.unwrap_or(0.2);
    let mid = vth.map_or_else(|| level.map_or(1.65, |(a, b)| 0.5 * (a + b)), |(a, b)| 0.5 * (a + b));
    let (von, voff) = w.uvlo.unwrap_or((0.5, 0.4));
    // the enable: 1 V of 1 V at `e`
    let enable = r.en.map(|p| {
        let (e, l) = (node(), node());
        let (a, b) = w.en.unwrap_or((mid + 0.5 * h, mid - 0.5 * h));
        units.push(json!({ "type": "gatedrv", "variant": "low", "p": { "vth": 0.5 * (a + b), "vhys": a - b, "vdd_uvlo": 0.5, "vdd_hys": 0.1, "tpd": 0, "iq": 0, "src_a": 10, "snk_a": 10 }, "pins": [p, r.vdd, gnd, e] }));
        units.push(src(l, gnd, "v(2,1)/max(v(3,1),0.1)".into(), &[e, r.vdd]));
        // an open pin: a shutdown pin is pulled up, an enable down
        // the pull-up is weak: the shutdown current of the table holds all the part takes
        units.push(load(p, if up[p] == "NSHDN" { r.vdd } else { gnd }, if up[p] == "NSHDN" { 1e8 } else { 2e5 }));
        l
    });
    // the boot supply against its lockout
    let boot_ok = w.hb_uvlo.zip(r.hb).map(|((a, b), (hb, hs))| {
        let (q, l) = (node(), node());
        units.push(json!({ "type": "gatedrv", "variant": "low", "p": { "vth": 0.5, "vhys": 0.1, "vdd_uvlo": a, "vdd_hys": a - b, "tpd": 0, "iq": 0, "src_a": 10, "snk_a": 10 }, "pins": [hb, hb, hs, q] }));
        units.push(src(l, gnd, "v(2,3)/max(v(4,3),0.1)".into(), &[q, hs, hb]));
        l
    });
    // the dead-time pin: 3 V behind 100 ohm, its current read
    let vr = v("v_rdt").unwrap_or(3.0);
    let slope = match w.rdt[..] {
        [(r1, _, d1), (r2, _, d2)] => Some(((d1 - d2) / (r1 - r2), d2 - (d1 - d2) / (r1 - r2) * r2)),
        _ => None,
    };
    let m = r.rdt.filter(|_| slope.is_some()).map(|p| {
        let m = node();
        units.push(src(m, gnd, format!("{vr}"), &[]));
        units.push(load(m, p, 100.0));
        units.push(load(p, gnd, 1e9));
        m
    });
    // the delays of a pair: a dead time the table gives beside them is met half-way, or makes the turn-on delay
    let mut td = w.td;
    if r.hb.is_some() {
        for k in 0..2 {
            match (td[k].0, td[1 - k].1, w.dt[k]) {
                (Some(a), Some(b), Some(d)) => {
                    let e = a - b - d;
                    td[k].0 = Some(a - 0.5 * e);
                    td[1 - k].1 = Some(b + 0.25 * e);
                }
                (None, Some(b), Some(d)) => td[k].0 = Some(b + d),
                _ => {}
            }
        }
    }
    let mut levels: Vec<usize> = Vec::new();
    for (k, o) in r.outs.iter().enumerate() {
        let s = usize::from(r.hb.is_some() && k == 1);
        // the logic level: each input against the middle, the smallest one counts
        let x = node();
        let mut p = Vec::new();
        let mut terms: Vec<String> = Vec::new();
        for &(pin, inv) in &o.ins {
            let q = format!("v({},1)", p.len() + 2);
            let m = match (o.tri, level, w.open) {
                (Some(true), Some((a, _)), Some((_, b))) | (Some(false), Some((_, a)), Some((b, _))) => 0.5 * (a + b),
                _ => mid,
            };
            terms.push(if inv { format!("({m}-{q})") } else { format!("({q}-{m})") });
            p.push(pin);
        }
        let mut e = terms.into_iter().reduce(|a, b| format!("min({a},{b})"))?;
        for g in enable.iter().chain(boot_ok.iter().filter(|_| k == 0)) {
            e = format!("min({e},20*v({},1)-10)", p.len() + 2);
            p.push(*g);
        }
        units.push(src(x, gnd, format!("5+limit({e},-5,5)"), &p));
        let (q, g) = (node(), node());
        let (mut on, off) = (td[s].0.unwrap_or(0.0), td[s].1.unwrap_or(0.0));
        let mut input = x;
        if let (Some(m), Some((k1, d0)), Some(p)) = (m, slope, r.rdt) {
            // the resistor's share of the turn-on delay: a capacitor charged by its current to 5 V
            let (y, z, c) = (node(), node(), node());
            units.push(json!({ "type": "gatedrv", "variant": "low", "p": { "vth": 5, "vhys": h, "vdd_uvlo": von, "vdd_hys": von - voff, "tpd": 0, "iq": 0, "src_a": 10, "snk_a": 10 }, "pins": [x, r.vdd, gnd, y] }));
            units.push(src(z, gnd, "1-v(2,1)/max(v(3,1),0.1)".into(), &[y, r.vdd]));
            units.push(cur(gnd, c, "limit(v(2,3)/100,0,0.0015)*limit((10-v(1,0))/1,0,1)".into(), &[m, p]));
            units.push(json!({ "type": "cap", "p": { "c": k1 * vr / 5.0 }, "pins": [c, gnd] }));
            units.push(json!({ "type": "vswitch", "p": { "von": 0.6, "voff": 0.4, "ron": 100, "roff": 1e12 }, "pins": [c, gnd, z, gnd] }));
            input = c;
            // the turn-on delay after the other output's turn-off delay
            on = off + d0;
        }
        // the edges of the blocks in the chain take their own time: one block, or two on the way off behind a dead-time capacitor
        let lag = if input == x { (3e-9, 3e-9) } else { (1.5e-9, 5.9e-9) };
        units.push(json!({ "type": "gatedrv", "variant": "low", "p": { "vth": 5, "vhys": if input == x { h } else { 0.2 }, "vdd_uvlo": von, "vdd_hys": von - voff, "tpd": (on - lag.0).max(0.0), "tpd_off": (off - lag.1).max(0.0), "iq": 0, "src_a": 10, "snk_a": 10 }, "pins": [input, r.vdd, gnd, q] }));
        units.push(src(g, gnd, "limit(v(2,1)/max(v(3,1),0.1),0,1)".into(), &[q, r.vdd]));
        levels.push(g);
        // the output stage: a resistance, at most the peak current
        let big = 1e3;
        let ((rs, rk), (ps, pk)) = (w.r[s], w.pk[s]);
        let (rs, rk) = (rs.or(ps.map(|i| 0.1 * vdd / i)).unwrap_or(1.0), rk.or(pk.map(|i| 0.1 * vdd / i)).unwrap_or(1.0));
        units.push(cur(o.top, o.src, format!("v(2,3)*limit(v(0,1)/{rs},-0.1,{})", ps.unwrap_or(big)), &[g, gnd]));
        units.push(cur(o.snk, o.low, format!("(1-v(2,3))*limit(v(0,1)/{rk},-0.1,{})", pk.unwrap_or(big)), &[g, gnd]));
        units.push(load(o.snk, o.low, 1e6));
        for &(pin, _) in &o.ins {
            units.push(load(pin, gnd, if o.tri.is_some() { 1.6e6 } else { 2e5 * r.outs.len() as f64 }));
        }
    }
    if let Some((hb, _)) = r.hb {
        // the boot diode or switch
        match w.boot[..] {
            [(i1, v1), (i2, v2)] => {
                // two points and the slope between them: a diode with its resistance
                let rs = v("boot_r").unwrap_or(0.0);
                let nf = (v2 - v1 - rs * (i2 - i1)) / (VT25 * (i2 / i1).ln());
                units.push(json!({ "type": "diode", "p": { "is": i1 / ((v1 - i1 * rs) / (nf * VT25)).exp(), "n": nf, "rs": rs, "tnom": 25 }, "pins": [r.vdd, hb] }));
            }
            [(i, x)] => {
                units.push(cur(r.vdd, hb, format!("max(v(0,1),0)*{}", i / x), &[]));
                units.push(load(hb, r.hb?.1, 1e7));
            }
            _ => units.push(load(hb, r.hb?.1, 1e7)),
        }
    }
    if let Some(q) = w.iq {
        // the enable takes the part to its shutdown current
        let mut p = levels.clone();
        let mut e = format!("{q}{}", (0..levels.len()).map(|k| format!("+{}*v({},1)", w.iq_ch.unwrap_or(0.0), k + 2)).collect::<String>());
        if let (Some(g), Some(o)) = (enable, w.iq_off) {
            e = format!("{o}+({e}-{o})*v({},1)", p.len() + 2);
            p.push(g);
        }
        units.push(cur(r.vdd, gnd, format!("({e})*limit(v(0,1),0,1)"), &p));
    }
    for &k in &r.more {
        // a split logic ground may differ from the power ground: it is tied only where both are the part's one ground
        if up[gnd] != "IN_REF" {
            units.push(load(gnd, k, 1e-3));
        }
    }
    let equiv = json!({ "type": "multi", "nodes": nodes - r.n, "p": {}, "units": units });
    let checks = bench(&equiv, &r, &w);
    let ns = |t: f64| format!("{} ns", n3(t * 1e9));
    let mut figs: Vec<String> = Vec::new();
    if let Some((a, b)) = w.vth {
        figs.push(format!("input thresholds {} V and {} V", n3(a), n3(b)));
    } else if let Some((a, b)) = w.level {
        figs.push(format!("input high from {} V, low up to {} V", n3(a), n3(b)));
    }
    if let (Some(a), Some(b)) = w.td[0] {
        figs.push(format!("delay {} on, {} off", ns(a), ns(b)));
    }
    for (rd, _, d) in &w.rdt {
        figs.push(format!("dead time {} with {}", ns(*d), format!("{} kOhm", n3(rd / 1e3))));
    }
    if let (Some(a), Some(b)) = w.pk[0] {
        figs.push(format!("peak {} source, {} sink", amp(a), amp(b)));
    }
    if let (Some(a), Some(b)) = w.r[0] {
        figs.push(format!("output {} up, {} down", ohm(a), ohm(b)));
    }
    if let Some((a, _)) = w.uvlo {
        figs.push(format!("VDD lockout {} V", n3(a)));
    }
    let mut user = HowText::datasheet(&job.mpn, &f.doc, &f.pages(&used));
    for t in &figs {
        user.figure(t.clone());
    }
    let skip = up.iter().any(|n| n == "SKIP_N");
    if skip {
        user.not_modelled("SKIP input");
    }
    if w.uvlo.is_none() {
        user.not_modelled("VDD lockout");
    }
    let detail = format!("built from datasheet values ({}) for a gate driver: {}{}{}", doc_text(f, &used), figs.join("; "), if skip { "; not modelled: SKIP input" } else { "" }, missing_text(&f.missing));
    Some(make(job, "datasheet-gatedrv", equiv, &checks, user, detail, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(names: &str, rows: &[(&str, f64)], change: Option<(&str, f64)>) -> EquivOut {
        let mut values: HashMap<String, f64> = rows.iter().map(|(k, v)| (k.to_string(), *v)).collect();
        if let Some((k, v)) = change {
            values.insert(k.into(), v);
        }
        let f = PartFacts { family: "driver".into(), doc: "ti/X.pdf".into(), values, ..Default::default() };
        let pins: Vec<String> = names.split(' ').map(String::from).collect();
        let job = EquivJob { id: "x".into(), mpn: "X".into(), kind: "regulator".into(), path: std::path::PathBuf::from("x.lib"), line: 1, native_only: false, mode: "encrypted".into() };
        fit_driver(&job, &pins, &f).unwrap()
    }

    #[test]
    fn the_bench_finds_a_wrong_figure() {
        let pair = [
            ("vdd_test", 12.0), ("vth", 1.8), ("vhys", 0.1), ("r_hi", 3.5), ("r_lo", 2.5), ("pk_hi", 1.8), ("pk_lo", 1.6), ("td_off", 2.6e-8), ("rdt1", 1e5), ("td_r1", 5.95e-7), ("dt_r1", 5.7e-7), ("rdt2", 1e4), ("td_r2", 1.05e-7), ("dt_r2", 8e-8),
            ("vdd_uvlo", 6.9), ("vdd_hys", 0.5), ("vb_uvlo", 6.6), ("vb_hys", 0.4), ("iq", 3.4e-4), ("boot_i", 1e-4), ("boot_v", 0.6), ("boot_i2", 0.1), ("boot_v2", 0.85), ("boot_r", 0.8),
        ];
        let w = Want {
            vdd: 12.0, vth: Some((1.8, 1.7)), r: [(Some(3.5), Some(2.5)); 2], pk: [(Some(1.8), Some(1.6)); 2], td: [(None, Some(2.6e-8)); 2], rdt: vec![(1e5, Some(5.95e-7), 5.7e-7), (1e4, Some(1.05e-7), 8e-8)], uvlo: Some((6.9, 6.4)),
            hb_uvlo: Some((6.6, 6.2)), iq: Some(3.4e-4), boot: vec![(1e-4, 0.6), (0.1, 0.85)], ..Default::default()
        };
        let names = "VDD HB HO HS RDT EN IN VSS LO";
        let up: Vec<String> = names.split(' ').map(String::from).collect();
        let r = roles(&up, &PartFacts::default()).unwrap();
        let c = bench(part(names, &pair, None).equiv.as_ref().unwrap(), &r, &w);
        assert!(c.len() > 25 && c.iter().all(|x| x.1 <= x.2), "{:?}", c.iter().filter(|x| x.1 > x.2).collect::<Vec<_>>());
        for (k, v, name) in [
            ("vth", 2.2, "input threshold up"), ("r_hi", 5.0, "source resistance"), ("r_lo", 3.2, "sink resistance"), ("pk_hi", 1.2, "peak source current"), ("pk_lo", 2.4, "peak sink current"), ("td_off", 4e-8, "turn-off delay"),
            ("dt_r1", 4e-7, "dead time"), ("dt_r2", 1.5e-7, "dead time"), ("vdd_uvlo", 7.4, "VDD lockout up"), ("vb_uvlo", 7.0, "HB lockout up"), ("vb_hys", 1.0, "HB lockout down"), ("iq", 6e-4, "supply current"), ("boot_v2", 1.1, "boot voltage drop"),
        ] {
            let c = bench(part(names, &pair, Some((k, v))).equiv.as_ref().unwrap(), &r, &w);
            assert!(c.iter().any(|x| x.0 == name && x.1 > x.2), "{k} {name}: {c:?}");
        }
    }

    #[test]
    fn the_senses_of_the_inputs() {
        // LM5110-3: A inverts, B does not; a record with the senses swapped fails every input check
        let rows = [("vdd_test", 12.0), ("lvl_hi", 2.2), ("lvl_lo", 0.8), ("vhys", 0.4), ("pk_hi", 3.0), ("pk_lo", 5.0), ("td_on", 2.5e-8), ("td_off", 2.5e-8), ("vdd_uvlo", 2.9), ("vdd_hys", 0.23), ("inv_a", 1.0)];
        let names = "IN_A IN_B NSHDN IN_REF VCC OUT_A OUT_B VEE";
        let up: Vec<String> = names.split(' ').map(String::from).collect();
        let f = PartFacts { values: HashMap::from([("inv_a".to_string(), 1.0)]), ..Default::default() };
        let r = roles(&up, &f).unwrap();
        let w = Want { vdd: 12.0, level: Some((2.2, 0.8)), hys: Some(0.4), pk: [(Some(3.0), Some(5.0)); 2], td: [(Some(2.5e-8), Some(2.5e-8)); 2], uvlo: Some((2.9, 2.67)), ..Default::default() };
        let c = bench(part(names, &rows, None).equiv.as_ref().unwrap(), &r, &w);
        assert!(c.iter().all(|x| x.1 <= x.2), "{:?}", c.iter().filter(|x| x.1 > x.2).collect::<Vec<_>>());
        let c = bench(part(names, &rows, Some(("inv_a", 0.0))).equiv.as_ref().unwrap(), &r, &w);
        assert!(c.iter().any(|x| x.0 == "input levels" && x.1 > x.2), "{c:?}");
    }
}
