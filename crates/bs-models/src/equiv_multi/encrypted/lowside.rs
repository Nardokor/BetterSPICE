//! Current-mode controllers with one low-side gate output (step-up and LED drivers), built from datasheet values.
//!
//! The record is the engine's `pwmctl` `cmode` in a `multi`. The parts around it follow the block diagrams: the error amplifier as a
//! controlled current into COMP, its input from the feedback pin or from the two current-sense pins, the level shift between
//! COMP and the switch current, the soft-start current with its clamp on COMP, the dimming and overvoltage inputs, the
//! oscillator resistor at RT, the regulators at VCC and VREF, and the gate stages.
//!
//! A part with its switch inside has SW for the gate: the block reads the current from the drop across the switch.
//!
//! Every figure is measured on the finished record in the live engine ([`bench`]).

use super::bench::{at, cross, dc, pulse, put, ramp, res, wave, Checks, Rig};
use super::ldo::El;
use super::*;

const LIM_REF: f64 = 0.02;
const LIM_FREQ: f64 = 0.05;
const LIM_DUTY: f64 = 0.03;
const LIM_AMP: f64 = 0.10;
const LIM_REG: f64 = 0.01;

#[derive(Clone, Debug)]
struct Roles {
    n: usize,
    vin: usize,
    gnd: usize,
    more: Vec<usize>,
    comp: usize,
    /// switch-current and gate pins, or the node of the switch inside
    is: Option<usize>,
    gate: Option<usize>,
    sw: Option<usize>,
    /// feedback pin, or the two pins of the current-sense amplifier
    fb: Option<usize>,
    csp: Option<usize>,
    csn: Option<usize>,
    /// set point of the current
    iadj: Option<usize>,
    vcc: Option<usize>,
    vref: Option<usize>,
    rt: Option<usize>,
    ss: Option<usize>,
    /// on while high
    dim: Option<usize>,
    /// off while high
    dis: Option<usize>,
    en: Option<usize>,
    ovp: Option<usize>,
    ddrv: Option<usize>,
    imon: Option<usize>,
    ilim: Option<usize>,
    /// inputs of the amplifier that feeds the feedback pin
    hs: Option<(usize, usize)>,
}

fn roles(up: &[String]) -> Option<Roles> {
    let one = |names: &[&str]| names.iter().find_map(|a| up.iter().position(|n| n == a));
    let g: Vec<usize> = up.iter().enumerate().filter(|(_, n)| ["GND", "AGND", "PGND", "PAD", "DAP"].contains(&n.as_str())).map(|(k, _)| k).collect();
    Some(Roles {
        n: up.len(),
        vin: one(&["VIN", "VDD"])?,
        gnd: *g.first()?,
        more: g[1..].to_vec(),
        comp: one(&["COMP"])?,
        is: one(&["IS", "ISNS"]),
        gate: one(&["GATE", "GDRV"]),
        sw: one(&["SW"]),
        fb: one(&["FB", "CSH"]),
        csp: one(&["CSP"]),
        csn: one(&["CSN"]),
        iadj: one(&["IADJ"]),
        vcc: one(&["VCC", "BP"]),
        vref: one(&["VREF", "VS"]),
        rt: one(&["RT", "RT_SYNC", "FSET"]),
        ss: one(&["SS", "SS_SD"]),
        dim: one(&["PWM", "NDIM", "DIM_PWM", "DIM"]),
        dis: one(&["DIS"]),
        en: one(&["EN"]),
        ovp: one(&["OVP", "OV"]),
        ddrv: one(&["DDRV"]),
        imon: one(&["IMON"]),
        ilim: one(&["ILIM"]),
        hs: one(&["HSP"]).zip(one(&["HSN"])),
    })
}

/// SI units.
#[derive(Clone, Debug, Default)]
struct Want {
    vin: f64,
    /// set point at the feedback, or across the sense pins at this voltage of the adjust pin
    fb: f64,
    adj: Option<(f64, f64)>,
    /// a second row of the adjust pin: (its voltage, set point)
    adj2: Option<(f64, f64)>,
    /// largest effective voltage at the adjust pin
    adj_top: Option<f64>,
    gm: Option<f64>,
    /// the transconductance counts at the sense pins, not behind their amplifier
    gm_cs: bool,
    source: Option<f64>,
    sink: Option<f64>,
    /// COMP over the switch-current pin at no current
    shift: f64,
    /// gain from the switch-current pin to COMP
    acs: f64,
    ilim: Option<f64>,
    dmax: Option<f64>,
    /// (resistor at RT, frequency); one row where nothing sets it
    freq: Vec<(f64, f64)>,
    vcc: Option<(f64, Option<f64>)>,
    vref: Option<(f64, Option<f64>)>,
    uvlo: Option<(f64, f64)>,
    /// the lockout reads VIN, not VCC
    uvlo_vin: bool,
    iss: Option<f64>,
    /// rising and falling thresholds: dimming, overvoltage, enable, disable
    dim: Option<(f64, f64)>,
    ovp: Option<(f64, f64)>,
    en: Option<(f64, f64)>,
    dis: Option<(f64, f64)>,
    r_gate: (Option<f64>, Option<f64>),
    r_ddrv: (Option<f64>, Option<f64>),
    iq: Option<f64>,
    /// the supply current of the table is taken with the dimming input low
    iq_dim: bool,
    /// resistance of the switch inside; its currents then stand for the voltages at the switch-current pin
    ron: Option<f64>,
    /// the dimming levels are limits: high from the first, low up to the second
    dim_lim: Option<(f64, f64)>,
    mon: Option<f64>,
    /// least transconductance of the high-side amplifier
    hs_gm: Option<f64>,
}

impl Want {
    /// Volts at the amplifier's input per volt at the pins that are sensed: the current-sense amplifier's gain.
    fn gain(&self) -> f64 {
        if self.gm_cs { 1.0 } else { self.adj.map_or(1.0, |a| a.0 / a.1) }
    }
}

/// The mean voltage at the sense resistor of a step-up converter around the part, once it has settled.
fn converter(rig: &Rig, r: &Roles, w: &Want, mut e: Vec<El>, f0: f64) -> Option<f64> {
    let (io, ratio) = (0.5, 1.5);
    let vout = ratio * w.vin;
    let d = 1.0 - 1.0 / ratio;
    let i_in = io * ratio;
    let l = w.vin * d / f0 / (0.3 * i_in);
    let rs = w.fb / io;
    // the switch resistor: the peak current at 40 % of the limit
    let r_is = 0.4 * w.ilim.unwrap_or(0.25) / (1.15 * i_in);
    let co = d / (0.02 * f0) / (vout / io);
    // the crossover a quarter of the output pole: the capacitor at COMP from the gain round the loop
    let per_volt = if r.sw.is_some() { 1.0 / w.acs } else { 1.0 / (w.acs * r_is) };
    let gm = w.gm.map_or(2.5e-4, |g| g * w.gain());
    let cc = gm * per_volt * 0.5 * (1.0 - d) * rs / (0.03 * f0);
    e.retain(|x| x.0 != "RSW" && x.0 != "ISW");
    let node = if r.sw.is_some() { "sw" } else { "x" };
    e.extend([
        dc("VSS", 4.5, "ss"),
        ("L1", "ind", json!({ "l": l }), vec!["in", node]),
        ("D1", "diode", json!({ "is": 1e-7, "n": 1.0 }), vec![node, "out"]),
        ("CO", "cap", json!({ "c": co }), vec!["out", "0"]),
        ("CC", "cap", json!({ "c": cc }), vec!["comp", "0"]),
    ]);
    if r.sw.is_none() {
        let on = 0.5 * w.vcc.map_or(w.vin, |v| v.0);
        e.push(("S1", "vswitch", json!({ "ron": 0.02, "roff": 1e7, "von": on, "voff": 0.8 * on }), vec!["x", "is", "gate", "0"]));
        e.push(res("RIS", r_is, "is", "0"));
    }
    let (hi, lo) = if r.csp.is_some() && r.csn.is_some() {
        e.extend([res("RS", rs, "csp", "csn"), res("RL", (vout - w.fb) / io, "csn", "0"), res("RW", 1e-4, "out", "csp")]);
        ("csp", Some("csn"))
    } else {
        let pin = if r.csp.is_some() { "csp" } else { "fb" };
        e.extend([res("RL", (vout - w.fb) / io, "out", pin), res("RS", rs, pin, "0")]);
        (pin, None)
    };
    let stop = 1200.0 / f0;
    let x = rig.tran(&e, stop, 0.02 / f0)?;
    let (h, l) = (wave(&x, hi)?, lo.map(|n| wave(&x, n)));
    let at = |k: usize| Some(h[k] - match &l { Some(v) => v.as_ref()?[k], None => 0.0 });
    // the mean over the last 200 periods, weighted by the steps
    let (mut sum, mut time) = (0.0, 0.0);
    for k in 1..x.t.len() {
        if x.t[k] > stop - 200.0 / f0 {
            sum += 0.5 * (at(k)? + at(k - 1)?) * (x.t[k] - x.t[k - 1]);
            time += x.t[k] - x.t[k - 1];
        }
    }
    (time > 0.0).then(|| sum / time)
}

fn bench(equiv: &Value, r: &Roles, w: &Want) -> Checks {
    let mut on = vec![(r.vin, "in"), (r.gnd, "0"), (r.comp, "comp")];
    on.extend(r.more.iter().map(|&k| (k, "0")));
    for (k, n) in [(r.fb, "fb"), (r.csp, "csp"), (r.csn, "csn"), (r.iadj, "adj"), (r.vcc, "vcc"), (r.vref, "vref"), (r.rt, "rt"), (r.ss, "ss"), (r.dim, "dim"), (r.dis, "dis"), (r.en, "en"), (r.ovp, "ovp"), (r.ddrv, "ddrv"), (r.imon, "imon"), (r.ilim, "ilim"), (r.is, "is"), (r.gate, "gate"), (r.sw, "sw")] {
        if let Some(k) = k {
            on.push((k, n));
        }
    }
    if let Some((p, n)) = r.hs {
        on.extend([(p, "hsp"), (n, "hsn")]);
    }
    let rig = Rig::new(equiv, r.n, &on);
    let r0 = w.freq[0].0;
    let f0 = w.freq[0].1;
    // the sensed voltage: at the feedback pin, or across the sense pins at the input voltage
    let sense = |v: f64| -> Vec<El> { if r.csp.is_some() && r.csn.is_some() { vec![dc("VCSN", w.vin, "csn"), ("VCSP", "vdc", json!({ "v": v }), vec!["csp", "csn"])] } else { vec![dc("VCSP", v, if r.csp.is_some() { "csp" } else { "fb" })] } };
    let base = |rt: f64| -> Vec<El> {
        vec![
            dc("VIN", w.vin, "in"),
            res("RT", rt, "rt", "0"),
            dc("VADJ", w.adj.map_or(1.0, |a| a.0), "adj"),
            dc("VDIM", 3.0, "dim"),
            dc("VEN", 3.0, "en"),
            dc("VDIS", 0.0, "dis"),
            dc("VOVP", 0.0, "ovp"),
            dc("VLIM", w.ilim.unwrap_or(0.25), "ilim"),
            ("CV", "cap", json!({ "c": 1e-7 }), vec!["vcc", "0"]),
            // a switch inside: 1 kohm from the input to its node, and 1 A into it per volt at `is`
            res("RSW", 1e3, "in", "sw"),
            ("ISW", "bsrc", json!({ "out": "i", "expr": "v(2,3)" }), vec!["0", "sw", "is", "0"]),
        ]
    };
    // the gate, or what the switch inside takes from the input voltage
    let drive = |x: &bs_engine::Waves| -> Option<Vec<f64>> { if r.sw.is_some() { Some(wave(x, "in")?.iter().zip(wave(x, "sw")?).map(|(a, b)| a - b).collect()) } else { wave(x, "gate").cloned() } };
    let ss = dc("VSS", 4.5, "ss");
    let op = |v: f64, more: &[El], drop: &[&str]| {
        let mut e = base(r0);
        e.extend(sense(v));
        e.extend_from_slice(more);
        e.retain(|x| !drop.contains(&x.0));
        rig.op(&e)
    };
    let mut c = Checks::new();
    let hold = [dc("VC", w.shift + 0.5, "comp"), dc("VIS", 0.0, "is"), ss.clone()];
    let ic = |v: f64, adj: Option<f64>| {
        let mut h = hold.to_vec();
        if let Some(a) = adj {
            h.push(dc("VADJ2", a, "adj"));
        }
        op(v, &h, if adj.is_some() { &["VADJ"] } else { &[] }).and_then(|p| p.i("VC")).map(|x| -x)
    };
    let point = |set: f64, adj: Option<f64>| {
        let d = 0.01 * set;
        let (a, b) = (ic(set - d, adj)?, ic(set + d, adj)?);
        let gm = (a - b) / (2.0 * d);
        Some((gm, set + 0.5 * (a + b) / gm))
    };
    let p0 = point(w.fb, None);
    put(&mut c, "set point", p0.map(|p| rel(p.1, w.fb)), LIM_REF);
    if let Some((a, v)) = w.adj2 {
        put(&mut c, "set point at the second adjust voltage", point(v, Some(a)).map(|p| rel(p.1, v)), LIM_REF);
    }
    if let Some(g) = w.gm {
        put(&mut c, "amplifier transconductance", p0.map(|p| rel(p.0 / w.gain(), g)), LIM_AMP);
    }
    if let Some(i) = w.source {
        put(&mut c, "COMP source current", ic(0.0, None).map(|x| rel(x, i)), LIM_AMP);
    }
    if let Some(i) = w.sink {
        put(&mut c, "COMP sink current", ic(3.0 * w.fb, None).map(|x| rel(-x, i)), LIM_AMP);
    }
    for (x, net, names) in [(w.vcc, "vcc", ["VCC", "VCC current limit"]), (w.vref, "vref", ["VREF", "VREF current limit"])] {
        if let Some((v, il)) = x {
            put(&mut c, names[0], op(w.fb, &hold, &[]).and_then(|p| p.v(net)).map(|x| rel(x, v)), LIM_REG);
            if let Some(il) = il {
                let mut h = hold.to_vec();
                h.push(dc("VX", 0.0, net));
                put(&mut c, names[1], op(w.fb, &h, &[]).and_then(|p| p.i("VX")).map(|x| rel(x.abs(), il)), LIM_ILIM);
            }
        }
    }
    if let Some(i) = w.iss {
        put(&mut c, "soft-start current", op(w.fb, &[hold[0].clone(), hold[1].clone(), dc("VSS", 1.0, "ss")], &[]).and_then(|p| p.i("VSS")).map(|x| rel(x.abs(), i)), LIM_AMP);
        // SS below COMP takes COMP with it
        put(&mut c, "COMP under SS", op(0.0, &[hold[1].clone(), dc("VSS", 1.0, "ss")], &[]).and_then(|p| p.v("comp")).map(|v| v - 1.0), 0.05);
    }
    if let Some(q) = w.iq {
        let more = [dc("VC", 0.2, "comp"), dc("VIS", 0.0, "is"), ss.clone()];
        let more = if w.iq_dim { [&more[..], &[dc("VD0", 0.0, "dim")]].concat() } else { more.to_vec() };
        put(&mut c, "supply current", op(w.fb, &more, if w.iq_dim { &["VDIM"] } else { &[] }).and_then(|p| p.i("VIN")).map(|i| rel(i, q)), LIM_IQ);
    }
    if let (Some(g), Some(_)) = (w.mon, r.imon) {
        put(&mut c, "current monitor", op(0.1, &hold, &[]).and_then(|p| p.v("imon")).map(|v| rel(v, 0.1 * g)), LIM_AMP);
    }
    if let Some(g) = w.hs_gm {
        // 1 mV across its inputs: the current into the feedback pin
        let more = [dc("VHN", w.vin, "hsn"), ("VHP", "vdc", json!({ "v": 1e-3 }), vec!["hsp", "hsn"])];
        let mut h = hold.to_vec();
        h.extend(more);
        put(&mut c, "high-side amplifier", op(w.fb, &h, &[]).and_then(|p| p.i("VCSP")).map(|i| at_least(i.abs() / 1e-3, g)), LIM_BOUND);
    }
    // ---- the running part: COMP wide open, the switch current pin at ground
    let run = |rt: f64, more: &[El], drop: &[&str], stop: f64| {
        let mut e = base(rt);
        e.extend(sense(0.0));
        e.push(ss.clone());
        e.extend_from_slice(more);
        e.retain(|x| !drop.contains(&x.0));
        rig.tran(&e, stop, 0.01 / f0)
    };
    let quiet = [dc("VIS", 0.0, "is"), dc("VC", w.shift + 1.5 * w.acs, "comp")];
    let top = if r.sw.is_some() { w.vin } else { w.vcc.map_or(w.vin, |v| v.0) };
    for &(rt, f) in &w.freq {
        let x = run(rt, &quiet, &[], 14.0 / f);
        let ups = x.as_ref().and_then(|x| {
            let g = &drive(x)?;
            let (mut u, mut t) = (Vec::new(), 2.0 / f);
            while let Some(k) = cross(&x.t, g, 0.5 * top, true, t) {
                u.push(k);
                t = k + 0.02 / f;
            }
            (u.len() > 4).then(|| (u.len() - 1) as f64 / (u[u.len() - 1] - u[0]))
        });
        put(&mut c, "switching frequency", ups.map(|g| rel(g, f)), LIM_FREQ);
        if let (Some(d), true) = (w.dmax, rt == r0) {
            let got = x.as_ref().and_then(|x| {
                let g = &drive(x)?;
                let a = cross(&x.t, g, 0.5 * top, true, 4.0 / f)?;
                Some((cross(&x.t, g, 0.5 * top, false, a)? - a) * f)
            });
            put(&mut c, "largest duty", got.map(|g| g - d), LIM_DUTY);
        }
    }
    // the switch current that ends a pulse: a ramp at IS within one period
    let trip = |comp: f64, top_v: f64| {
        let t = 0.5 / f0;
        let x = run(r0, &[dc("VC", comp, "comp"), pulse("VIS", "is", 0.0, top_v, 4.05 / f0, t, 1.0)], &[], 5.5 / f0)?;
        let g = &drive(&x)?;
        let b = cross(&x.t, g, 0.5 * top, false, 4.1 / f0)?;
        at(&x.t, wave(&x, "is")?, b)
    };
    let i_mid = w.ilim.map_or(0.1, |l| 0.5 * l);
    if r.sw.is_none() {
        put(&mut c, "COMP over the switch current", trip(w.shift + w.acs * i_mid, 2.0 * i_mid).map(|v| (v - i_mid) * w.acs / w.shift.max(0.5)), LIM_AMP);
    }
    if let Some(l) = w.ilim {
        put(&mut c, "switch current limit", trip(w.shift + 3.0 * w.acs * l, 2.0 * l).map(|v| rel(v, l)), LIM_AMP);
    }
    // ---- the running step-up converter: 0.5 A into a load at 1.5 times the input, its current sensed as the datasheet draws it
    put(&mut c, "load current of the running converter", converter(&rig, r, w, base(r0), f0).map(|v| rel(v, w.fb)), LIM_REF);
    // ---- the gate stages, loaded with 100 ohm
    let (g0, g1) = w.r_gate;
    if g0.is_some() || g1.is_some() {
        let rl = 100.0;
        if let Some(x) = g0 {
            let mut q = quiet.to_vec();
            q.push(res("RL", rl, "gate", "0"));
            // against VCC at the same moment: the load takes more than its regulator gives
            let got = run(r0, &q, &[], 6.0 / f0).and_then(|y| {
                let (v, s) = (wave(&y, "gate")?, wave(&y, if r.vcc.is_some() { "vcc" } else { "in" })?);
                let mut o: Vec<f64> = (0..v.len()).filter(|&k| y.t[k] > 2.0 / f0 && v[k] > 0.7 * s[k]).map(|k| (s[k] - v[k]) / v[k] * rl).collect();
                o.sort_by(f64::total_cmp);
                o.get(o.len() / 2).copied()
            });
            put(&mut c, "gate source resistance", got.map(|g| rel(g, x)), LIM_AMP * 1.5);
        }
        if let Some(x) = g1 {
            let more = [dc("VC", 0.2, "comp"), dc("VIS", 0.0, "is"), ss.clone(), super::bench::into("IG", 0.02, "gate")];
            put(&mut c, "gate sink resistance", op(w.fb, &more, &[]).and_then(|p| p.v("gate")).map(|v| rel(v / 0.02, x)), LIM_AMP);
        }
    }
    if let (Some(_), (a, b)) = (r.ddrv, w.r_ddrv) {
        let of = |d: f64, i: f64| {
            let mut h = hold.to_vec();
            h.extend([dc("VD", d, "dim"), super::bench::into("ID", i, "ddrv")]);
            op(w.fb, &h, &["VDIM"])
        };
        if let Some(x) = a {
            put(&mut c, "DDRV source resistance", of(3.0, -0.01).and_then(|p| Some((p.v("vcc")? - p.v("ddrv")?) / 0.01)).map(|g| rel(g, x)), LIM_AMP);
        }
        if let Some(x) = b {
            put(&mut c, "DDRV sink resistance", of(0.0, 0.01).and_then(|p| p.v("ddrv")).map(|v| rel(v / 0.01, x)), LIM_AMP);
        }
    }
    if let Some(x) = w.ron {
        // 1 A into the closed switch: the lowest voltage at its node
        let got = run(r0, &[dc("VIS", 1.0, "is"), quiet[1].clone()], &[], 6.0 / f0).and_then(|y| Some(wave(&y, "sw")?.iter().zip(&y.t).filter(|(_, t)| **t > 2.0 / f0).fold(f64::MAX, |a, (v, _)| a.min(*v))));
        put(&mut c, "switch resistance", got.map(|g| rel(g / (1.0 + w.vin / 1e3), x)), LIM_AMP);
    }
    // ---- the levels that start and stop the gate: slow ramps, the pulses counted against them
    let t = 200.0 / f0;
    let edges = |id: &'static str, net: &'static str, a: f64, b: f64, high_on: bool| {
        let mut q = quiet.to_vec();
        q.push(ramp("VQ", net, a, b, t));
        let x = run(r0, &q, &[id], 2.01 * t)?;
        let (g, v) = (&drive(&x)?, wave(&x, net)?);
        let mut ups = Vec::new();
        let mut k = 0.0;
        while let Some(u) = cross(&x.t, g, 0.2 * top, true, k) {
            ups.push(u);
            k = u + 0.02 / f0;
        }
        let gap = 2.5 / f0;
        let of = |t: f64| at(&x.t, v, t);
        if high_on {
            // first pulse on the way up, last one on the way down
            Some((of(*ups.first()?)?, of(*ups.last()?)?))
        } else {
            let k = ups.windows(2).position(|p| p[1] - p[0] > gap)?;
            Some((of(ups[k])?, of(ups[k + 1])?))
        }
    };
    for (x, id, net, high_on, names) in [
        (w.dim, "VDIM", "dim", true, ["dimming threshold up", "dimming threshold down"]),
        (w.en, "VEN", "en", true, ["enable threshold up", "enable threshold down"]),
        (w.ovp, "VOVP", "ovp", false, ["overvoltage threshold up", "overvoltage threshold down"]),
        (w.dis, "VDIS", "dis", false, ["disable threshold up", "disable threshold down"]),
    ] {
        if let Some((u, d)) = x {
            let got = edges(id, net, 0.0, 1.5 * u, high_on);
            put(&mut c, names[0], got.map(|g| rel(g.0, u)), LIM_VTH);
            put(&mut c, names[1], got.map(|g| rel(g.1, d)), LIM_VTH);
        }
    }
    if let Some((h, l)) = w.dim_lim {
        let ok = edges("VDIM", "dim", 0.0, 1.5 * h, true).is_some_and(|g| g.0 <= h && g.1 >= l);
        put(&mut c, "dimming levels", Some(if ok { 0.05 } else { 1.0 }), LIM_VTH);
    }
    if let Some((u, d)) = w.uvlo {
        // VCC driven from outside, or VIN
        let got = if w.uvlo_vin { edges("VIN", "in", 0.5 * u, 1.5 * u, true) } else { edges("CV", "vcc", 0.5 * u, 1.5 * u, true) };
        put(&mut c, "lockout up", got.map(|g| rel(g.0, u)), LIM_REF);
        put(&mut c, "lockout down", got.map(|g| rel(g.1, d)), LIM_REF);
    }
    c
}

/// Figures: `vin_nom`; `fb_ref`, or `cs_ref` at `adj_v` with `cs_ref2` at `adj_v2` and `adj_clamp`; `gm_ea`, `i_ea_src`, `i_ea_snk`; `lvl_shift`,
/// `cs_amp`, `cs_limit`, `dmax`, `blank`; `f1` at `rt1`, `f2` at `rt2`; `vcc_reg`, `ilim_vcc`, `vref_o`, `ilim_vref_o`; `uvlo_on`, `uvlo_off`,
/// `uvlo_vin`; `i_ss`; `dim_on`, `dim_off`, `ov_on`, `ov_off`, `en_hi`, `en_hys`, `dis_on`, `dis_off`; `r_hi`, `r_lo`, `r_dd_hi`, `r_dd_lo`; `iq`, `k_mon`.
pub(super) fn fit_lowside(job: &EquivJob, pins: &[String], f: &PartFacts) -> Option<EquivOut> {
    let up = upins(pins);
    let mut r = roles(&up)?;
    if r.is.is_none() && r.sw.is_none() || r.gate.is_none() && r.sw.is_none() {
        return None;
    }
    if r.iadj.is_none() && f.v("adj_v").is_some() {
        // the dimming pin sets the current
        r.iadj = r.dim.take();
    }
    let mut used: Vec<&'static str> = Vec::new();
    let mut v = |k: &'static str| {
        let x = f.v(k);
        if x.is_some() && !used.contains(&k) {
            used.push(k);
        }
        x
    };
    let adj = r.iadj.and(v("adj_v").zip(v("cs_ref")));
    // a level without a hysteresis in the table gets 10 mV
    let hyst = |a: Option<f64>, b: Option<f64>| a.map(|x| (x, b.unwrap_or(x - 0.01)));
    let w = Want {
        vin: v("vin_nom")?,
        fb: v("fb_ref").or(adj.map(|a| a.1))?,
        adj,
        adj2: v("adj_v2").zip(v("cs_ref2")),
        adj_top: v("adj_clamp"),
        gm: v("gm_ea"),
        gm_cs: v("gm_cs").is_some_and(|x| x > 0.5),
        source: v("i_ea_src"),
        sink: v("i_ea_snk"),
        shift: v("lvl_shift").or(r.sw.map(|_| 0.5))?,
        // COMP from 0.5 V to 2 V for a switch inside, where the datasheet gives no slope
        acs: v("cs_amp").unwrap_or(if r.sw.is_some() { 1.5 / f.v("i_sw_lim")? } else { 1.0 }),
        ilim: v("cs_limit").or(v("i_sw_lim")),
        dmax: v("dmax"),
        freq: [(v("rt1"), v("f1")), (v("rt2"), v("f2"))].into_iter().filter_map(|(a, b)| b.map(|b| (a.unwrap_or(1e5), b))).collect(),
        vcc: r.vcc.and(v("vcc_reg")).map(|x| (x, v("ilim_vcc"))),
        vref: r.vref.and(v("vref_o")).map(|x| (x, v("ilim_vref_o"))),
        uvlo: hyst(v("uvlo_on"), v("uvlo_off")),
        uvlo_vin: v("uvlo_vin").is_some_and(|x| x > 0.5),
        iss: r.ss.and(v("i_ss")),
        dim: r.dim.and(hyst(v("dim_on"), v("dim_off"))),
        ovp: r.ovp.and(hyst(v("ov_on"), v("ov_off"))),
        en: r.en.and(v("en_hi").zip(v("en_hys")).map(|(a, h)| (a, a - h))),
        dis: r.dis.and(hyst(v("dis_on"), v("dis_off"))),
        r_gate: (v("r_hi"), v("r_lo")),
        r_ddrv: (v("r_dd_hi"), v("r_dd_lo")),
        iq: v("iq").or(v("iq_dim0")),
        iq_dim: f.v("iq_dim0").is_some(),
        ron: r.sw.and(v("ron")),
        dim_lim: r.dim.and(v("dim_hi").zip(v("dim_lo"))),
        mon: r.imon.and(v("k_mon")),
        hs_gm: r.hs.and(v("gm_hs")),
    };
    if w.freq.is_empty() {
        return None;
    }
    let gnd = r.gnd;
    let mut nodes = r.n;
    let mut node = || {
        nodes += 1;
        nodes - 1
    };
    let mut units: Vec<Value> = Vec::new();
    let bs = |out: &str, a: usize, b: usize, expr: String, more: &[usize]| {
        let mut p = vec![a, b];
        p.extend_from_slice(more);
        json!({ "type": "bsrc", "p": { "out": out, "expr": expr }, "pins": p })
    };
    let load = |a: usize, b: usize, ohm: f64| json!({ "type": "res", "p": { "r": ohm }, "pins": [a, b] });
    // ---- the regulators
    let reg = |a: usize, k: usize, (x, il): (f64, Option<f64>)| json!({ "type": "ldo", "variant": "fixed3", "p": { "vset": x, "ilim": il.unwrap_or(0.02), "vdo": 0.3, "iq": 0, "rdis": 1e8 }, "pins": [a, gnd, k] });
    let vcc = match (r.vcc, w.vcc) {
        (Some(k), Some(x)) => {
            units.push(reg(r.vin, k, x));
            k
        }
        _ => r.vin,
    };
    if let (Some(k), Some(x)) = (r.vref, w.vref) {
        units.push(reg(r.vin, k, x));
    }
    // ---- the switches of the part: 1 V where it may run. Each level goes through a comparator with its hysteresis
    let rail = node();
    units.push(bs("v", rail, gnd, "5".into(), &[]));
    let mut gates: Vec<usize> = Vec::new();
    let mut dim = None;
    for (p, x, high_on) in [(r.dim, w.dim.or(w.dim_lim.map(|(h, l)| (INSIDE * h, l / INSIDE))), true), (r.en, w.en, true), (r.ovp, w.ovp, false), (r.dis, w.dis, false)] {
        let (Some(p), Some((u, d))) = (p, x) else { continue };
        let (th, q, g) = (node(), node(), node());
        units.push(bs("v", th, gnd, format!("{}", 0.5 * (u + d)), &[]));
        units.push(json!({ "type": "comparator", "p": { "hyst": u - d, "iq": 0, "tpd": 2e-8 }, "pins": [p, th, q, rail, gnd] }));
        units.push(bs("v", g, gnd, if high_on { "limit(v(2,1)/2.5-0.5,0,1)" } else { "1-limit(v(2,1)/2.5-0.5,0,1)" }.into(), &[q]));
        // an open pin: dimming and enable pulled up, the others down
        units.push(load(p, if high_on { rail } else { gnd }, 1e7));
        gates.push(g);
        if Some(p) == r.dim {
            dim = Some(g);
        }
    }
    // ---- the error amplifier
    let (gm, top) = (w.gm.unwrap_or(2.5e-4) * w.gain(), w.adj_top.unwrap_or(1e3));
    let set = match (r.iadj, w.adj) {
        // the set point follows the adjust pin up to its clamp
        (Some(k), Some((a, c))) => {
            units.push(load(k, gnd, 1e7));
            (format!("{}*limit(v(4,0),0,{top})", c / a), k)
        }
        _ => (format!("{}", w.fb), gnd),
    };
    let meas = match (r.fb, r.csp, r.csn) {
        (Some(k), ..) => (k, gnd),
        (None, Some(a), Some(b)) => (a, b),
        (None, Some(a), None) => (a, gnd),
        _ => return None,
    };
    units.push(load(meas.0, gnd, 1e7));
    if meas.1 != gnd {
        units.push(load(meas.1, gnd, 1e7));
    }
    let on = dim.map_or("1".to_string(), |_| "v(5,0)".to_string());
    units.push(bs("i", gnd, r.comp, format!("{on}*limit({gm}*({}-v(2,3)),-{},{})", set.0, w.sink.unwrap_or(1e-3), w.source.unwrap_or(1e-3)), &[meas.0, meas.1, set.1, dim.unwrap_or(gnd)]));
    // COMP between ground and 5 V, and not over SS
    let mut ends = "10*max(v(0,1)-5,0)-10*max(0-v(0,1),0)".to_string();
    if let (Some(s), Some(i)) = (r.ss, w.iss) {
        ends.push_str("+0.1*max(v(0,1)-v(2,1),0)");
        units.push(bs("i", rail, s, format!("{i}*limit(v(0,1)/0.1,0,1)"), &[]));
        units.push(load(s, gnd, 1e9));
    }
    units.push(bs("i", r.comp, gnd, ends, &[r.ss.unwrap_or(gnd)]));
    units.push(load(r.comp, gnd, 1e8));
    if let (Some((p, n)), Some(g), Some(k)) = (r.hs, w.hs_gm, r.fb) {
        // it takes from HSP what it gives to the feedback pin, ten times the least transconductance
        units.push(bs("i", p, k, format!("{}*max(v(0,2),0)", 10.0 * g), &[n]));
        units.push(load(p, gnd, 1e8));
        units.push(load(n, gnd, 1e8));
    }
    if let (Some(k), Some(g)) = (r.imon, w.mon) {
        units.push(bs("v", k, gnd, format!("limit({g}*v(2,3),0,{})", v("mon_clamp").unwrap_or(5.0)), &[meas.0, meas.1]));
    }
    // ---- the modulator: COMP less the level shift against the switch current; the block has 1.4 V of its own
    let (cb, sb, en, rt) = (node(), node(), node(), node());
    let lim = match r.ilim {
        // the limit is the voltage at its pin
        Some(k) => {
            units.push(load(k, gnd, 1e7));
            Some(k)
        }
        None => None,
    };
    let acs = w.acs;
    match lim {
        Some(k) => {
            units.push(bs("v", cb, gnd, format!("1.4+1+(v(2,1)-{})/{acs}-v(3,1)", w.shift), &[r.comp, k]));
            units.push(bs("v", sb, gnd, "v(2,1)-v(3,1)+1".into(), &[r.is?, k]));
        }
        None => {
            units.push(bs("v", cb, gnd, format!("1.4+(v(2,1)-{})/{acs}", w.shift), &[r.comp]));
            // 1 V per ampere of a switch inside
            units.push(bs("v", sb, gnd, w.ron.map_or("v(2,1)".into(), |x| format!("v(2,1)/{x}")), &[r.is.or(r.sw)?]));
        }
    }
    if let Some(k) = r.is {
        units.push(load(k, gnd, 1e7));
    }
    let product = (0..gates.len()).map(|k| format!("v({},1)", k + 2)).reduce(|a, b| format!("{a}*{b}")).unwrap_or("1".into());
    units.push(bs("v", en, gnd, format!("3*{product}"), &gates));
    // the oscillator: 1 V at RT, and a period that is a straight line in the resistor
    match (r.rt, &w.freq[..]) {
        (Some(k), rows) => {
            let (a, b) = match rows {
                [(r1, f1), (r2, f2), ..] => {
                    let b = (1.0 / f1 - 1.0 / f2) / (r1 - r2);
                    (1.0 / f1 - b * r1, b)
                }
                [(r1, f1)] => (0.0, 1.0 / (f1 * r1)),
                _ => return None,
            };
            let m = node();
            units.push(bs("v", m, gnd, "1".into(), &[]));
            units.push(load(m, k, 100.0));
            units.push(load(k, gnd, 1e9));
            // the resistor from the current it takes, in MHz per volt
            units.push(bs("v", rt, gnd, format!("1e-6/({a}+{b}*(100*v(3,1)/max(v(2,3),1e-6)))"), &[m, k]));
        }
        (None, rows) => units.push(bs("v", rt, gnd, format!("{}", rows[0].1 * 1e-6), &[])),
    }
    let (gx, d0) = (node(), node());
    let mut p = json!({ "fsw_v": 1e6, "fsw": w.freq[0].1, "cs_gain": 1, "cs_limit": if lim.is_some() { 1.0 } else { w.ilim.unwrap_or(10.0) }, "dmax": w.dmax.unwrap_or(0.9), "ss_time": 0, "iq": 0, "gate_drive": 10, "vclamp": 1000, "ea_gm": 1e-12, "ea_gain": 1, "vref": 1,
        "blanking": v("blank").unwrap_or(1e-7), "deadtime": 1e-8 });
    let sup = if w.uvlo_vin { r.vin } else { vcc };
    let (u, d) = w.uvlo.unwrap_or((1.0, 0.8));
    p["uvlo_on"] = json!(u);
    p["uvlo_off"] = json!(d);
    units.push(json!({ "type": "pwmctl", "variant": "cmode", "p": p, "pins": [sup, gnd, d0, cb, sb, gx, node(), en, rt] }));
    units.push(load(d0, gnd, 1e6));
    // the block pulls its enable up to the supply
    units.push(bs("i", sup, en, "-1e-6*v(0,1)".into(), &[]));
    // ---- the output stages
    let stage = |units: &mut Vec<Value>, pin: usize, drive: usize, level: f64, a: f64, b: f64| {
        units.push(json!({ "type": "vswitch", "p": { "von": 1.2 * level, "voff": 1.1 * level, "ron": a, "roff": 1e9 }, "pins": [vcc, pin, drive, gnd] }));
        units.push(json!({ "type": "vswitch", "p": { "von": 0.9 * level, "voff": level, "ron": b, "roff": 1e9 }, "pins": [pin, gnd, drive, gnd] }));
    };
    if let Some(k) = r.gate {
        stage(&mut units, k, gx, 1.5, w.r_gate.0.unwrap_or(2.0), w.r_gate.1.unwrap_or(2.0));
    } else if let Some(k) = r.sw {
        units.push(json!({ "type": "vswitch", "p": { "von": 1.8, "voff": 1.2, "ron": w.ron.unwrap_or(0.2), "roff": 1e8 }, "pins": [k, gnd, gx, gnd] }));
    }
    if let (Some(k), Some(g)) = (r.ddrv, dim) {
        stage(&mut units, k, g, 0.5, w.r_ddrv.0.unwrap_or(10.0), w.r_ddrv.1.unwrap_or(10.0));
    }
    if let Some(q) = w.iq {
        units.push(bs("i", r.vin, gnd, format!("{q}*limit(v(0,1),0,1)"), &[]));
    }
    for &k in &r.more {
        units.push(load(gnd, k, 1e-3));
    }
    let equiv = json!({ "type": "multi", "nodes": nodes - r.n, "p": {}, "units": units });
    let checks = bench(&equiv, &r, &w);
    let mut figs = vec![match w.adj {
        Some((a, c)) => format!("sense voltage IADJ / {}", n3(a / c)),
        None => format!("feedback {}", mv(w.fb)),
    }];
    figs.push(format!("{} kHz{}", n3(w.freq[0].1 / 1e3), if r.rt.is_some() { format!(" with {} kOhm at RT", n3(w.freq[0].0 / 1e3)) } else { String::new() }));
    if let Some(x) = w.ilim.filter(|_| lim.is_none()) {
        figs.push(format!("switch current limit {}", if r.sw.is_some() { amp(x) } else { mv(x) }));
    }
    if let Some(x) = w.dmax {
        figs.push(format!("duty up to {} %", n3(100.0 * x)));
    }
    if let Some((x, _)) = w.vcc {
        figs.push(format!("VCC {} V", n3(x)));
    }
    if let Some(x) = w.gm {
        figs.push(format!("error amplifier {} uS", n3(1e6 * x)));
    }
    let mut user = HowText::datasheet(&job.mpn, &f.doc, &f.pages(&used));
    for t in &figs {
        user.figure(t.clone());
    }
    if r.sw.is_some() {
        user.assumed("COMP 0.5 V to 2 V up to the current limit");
    }
    let mut open = vec!["slope current"];
    if r.rt.is_none() {
        open.insert(0, "oscillator setting");
    }
    for (n, t) in [("TSENSE", "thermal foldback"), ("DM", "frequency modulation"), ("RAMP", "dimming ramp"), ("PDRV", "dimming switch output"), ("FLT_N", "fault flag"), ("SYNC", "synchronisation"), ("ADIM", "analog dimming"), ("TEMP", "thermal foldback"), ("FAULT", "fault flag"), ("UVP", "undervoltage protection"), ("RC", "oscillator setting")] {
        if up.iter().any(|x| x == n) && !open.contains(&t) {
            open.push(t);
        }
    }
    for t in &open {
        user.not_modelled(*t);
    }
    let detail = format!("built from datasheet values ({}) for a low-side current-mode controller (pwmctl cmode block): {}; not modelled: {}{}", doc_text(f, &used), figs.join("; "), open.join(", "), missing_text(&f.missing));
    Some(make(job, "datasheet-controller", equiv, &checks, user, detail, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bench_finds_a_wrong_figure() {
        let names = "AGND COMP CSN CSP DDRV GATE IADJ IMON IS OVP PGND PWM RT_SYNC SS VCC VIN PAD";
        let rows = [
            ("vin_nom", 14.0), ("adj_v", 1.4), ("cs_ref", 0.1), ("adj_v2", 2.1), ("cs_ref2", 0.15), ("adj_clamp", 2.42), ("gm_ea", 1.21e-4), ("i_ea_src", 1.3e-4), ("i_ea_snk", 1.3e-4), ("lvl_shift", 1.6), ("cs_limit", 0.525), ("dmax", 0.93),
            ("rt1", 2e4), ("f1", 390e3), ("rt2", 4e4), ("f2", 200e3), ("vcc_reg", 7.5), ("ilim_vcc", 0.036), ("uvlo_on", 4.1), ("uvlo_off", 4.0), ("i_ss", 1e-5), ("dim_on", 2.5), ("dim_off", 2.3), ("ov_on", 1.24), ("ov_off", 1.2),
            ("r_hi", 5.4), ("r_lo", 4.3), ("r_dd_hi", 6.1), ("r_dd_lo", 5.2), ("iq", 1.8e-3), ("k_mon", 14.0), ("mon_clamp", 3.7),
        ];
        let pins: Vec<String> = names.split(' ').map(String::from).collect();
        let part = |change: Option<(&str, f64)>| {
            let mut values: HashMap<String, f64> = rows.iter().map(|(k, v)| (k.to_string(), *v)).collect();
            if let Some((k, v)) = change {
                values.insert(k.into(), v);
            }
            let f = PartFacts { family: "lowside".into(), doc: "ti/X.pdf".into(), values, ..Default::default() };
            let job = EquivJob { id: "x".into(), mpn: "X".into(), kind: "other".into(), path: std::path::PathBuf::from("x.lib"), line: 1, native_only: false, mode: "encrypted".into() };
            fit_lowside(&job, &pins, &f).unwrap()
        };
        let w = Want {
            vin: 14.0, fb: 0.1, adj: Some((1.4, 0.1)), adj2: Some((2.1, 0.15)), adj_top: Some(2.42), gm: Some(1.21e-4), source: Some(1.3e-4), sink: Some(1.3e-4), shift: 1.6, acs: 1.0, ilim: Some(0.525), dmax: Some(0.93),
            freq: vec![(2e4, 390e3), (4e4, 200e3)], vcc: Some((7.5, Some(0.036))), uvlo: Some((4.1, 4.0)), iss: Some(1e-5), dim: Some((2.5, 2.3)), ovp: Some((1.24, 1.2)), r_gate: (Some(5.4), Some(4.3)), r_ddrv: (Some(6.1), Some(5.2)),
            iq: Some(1.8e-3), mon: Some(14.0), ..Default::default()
        };
        let r = roles(&pins).unwrap();
        let c = bench(part(None).equiv.as_ref().unwrap(), &r, &w);
        assert!(c.len() >= 24 && c.iter().all(|x| x.1 <= x.2), "{:?}", c.iter().filter(|x| x.1 > x.2).collect::<Vec<_>>());
        for (k, v, name) in [
            ("cs_ref", 0.11, "set point"), ("gm_ea", 1.6e-4, "amplifier transconductance"), ("i_ea_src", 9e-5, "COMP source current"), ("lvl_shift", 2.0, "COMP over the switch current"), ("cs_limit", 0.4, "switch current limit"), ("dmax", 0.8, "largest duty"),
            ("f1", 440e3, "switching frequency"), ("vcc_reg", 7.0, "VCC"), ("ilim_vcc", 0.02, "VCC current limit"), ("uvlo_on", 4.4, "lockout up"), ("i_ss", 2e-5, "soft-start current"), ("dim_on", 2.9, "dimming threshold up"),
            ("ov_on", 1.5, "overvoltage threshold up"), ("r_hi", 8.0, "gate source resistance"), ("r_lo", 6.0, "gate sink resistance"), ("r_dd_hi", 9.0, "DDRV source resistance"), ("iq", 3e-3, "supply current"), ("k_mon", 10.0, "current monitor"),
        ] {
            let c = bench(part(Some((k, v))).equiv.as_ref().unwrap(), &r, &w);
            assert!(c.iter().any(|x| x.0 == name && x.1 > x.2), "{k} {name}: {c:?}");
        }
    }
}
