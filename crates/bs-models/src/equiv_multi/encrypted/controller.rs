//! Synchronous step-down controllers with the MOSFETs outside, built from datasheet values.
//!
//! The record is the engine's `pwmctl` in a `multi`: constant on-time, or voltage mode with the error amplifier at COMP where
//! the datasheet gives a ramp. What the block does not have stands around it:
//!
//! * the enable scaled to the block's 1.25 V and 1.15 V, without its pull-up;
//! * two output stages, each a pair of switches with the source and the sink resistance of the datasheet;
//! * the boot switch from the driver supply to the boot pin;
//! * the valley current limit: a current out of the TRIP pin, and no new on-time while the low side drops more than V(TRIP)
//!   over the datasheet ratio;
//! * in voltage mode the peak current limit across the high side;
//! * a reference input, and the termination output of a memory supply ([`super::terminator`]);
//! * the power-good output, and the linear regulators of the VREG pins.
//!
//! The on-time follows the duty (`ton_auto`), as in the parts, so the frequency is the datasheet's at any input. A part
//! with two outputs has the same around the second one ([`channels`]).
//!
//! Every figure is measured on the finished record in the live engine: a converter with ideal MOSFETs, inductor and
//! capacitor stands around it ([`bench`]).

use super::bench::{cross, dc, into, pulse, put, res, wave, Checks, Rig};
use super::ldo::El;
use super::*;

const LIM_REF: f64 = 0.01;
const LIM_SS: f64 = 0.20;
const LIM_FSW: f64 = 0.05;
const LIM_EN: f64 = 0.10;
const LIM_RDRV: f64 = 0.10;
const LIM_TRIP: f64 = 0.10;
const LIM_PG: f64 = 0.02;
const LIM_VREG: f64 = 0.01;
const LIM_BOOT: f64 = 0.15;

/// Pins of one output by role.
#[derive(Clone, Debug)]
struct Roles {
    n: usize,
    /// supply of the control part, whose undervoltage lockout the datasheet gives
    vcc: usize,
    /// supply of the drivers
    vdrv: usize,
    /// converter input, where the part has a pin for it
    vin: Option<usize>,
    gnd: Vec<usize>,
    fb: usize,
    sw: usize,
    boot: usize,
    dh: usize,
    dl: usize,
    en: Option<usize>,
    trip: Option<usize>,
    comp: Option<usize>,
    pg: Option<usize>,
    vreg5: Option<usize>,
    vreg3: Option<usize>,
    /// enable of the other output, or of the termination output
    off: Option<usize>,
    /// reference input, and the reference output that feeds it
    refin: Option<usize>,
    vref: Option<usize>,
}

fn roles(up: &[String]) -> Option<Roles> {
    let one = |names: &[&str]| names.iter().find_map(|a| up.iter().position(|n| n == a));
    let gnd: Vec<usize> = up.iter().enumerate().filter(|(_, n)| ["GND", "AGND", "GRND", "PGND", "PWPD", "PAD", "VTTGND", "CS_GND", "GSNS"].contains(&n.as_str())).map(|(k, _)| k).collect();
    let vreg5 = one(&["VREG5", "VREG", "BP5"]);
    let vcc = one(&["V5FILT", "V5IN", "VREG", "VREG5", "VDD"])?;
    Some(Roles {
        n: up.len(),
        vcc,
        vdrv: one(&["VDRV", "V5IN", "VREG5", "V5DRV", "BP5"]).unwrap_or(vcc),
        vin: one(&["VIN", "VDD"]),
        gnd: (!gnd.is_empty()).then_some(gnd)?,
        fb: one(&["VFB", "FB", "VDDQSET"]).or_else(|| one(&["VDDQSNS"]).filter(|_| up.iter().any(|n| n == "REFIN")))?,
        sw: one(&["SW", "LL"])?,
        boot: one(&["VBST", "BST", "BOOT"])?,
        dh: one(&["DRVH", "HDRV"])?,
        dl: one(&["DRVL", "LDRV"])?,
        en: one(&["EN", "ENABLE", "S5", "OTHER_EN"]),
        trip: one(&["TRIP", "CS"]),
        comp: one(&["COMP"]),
        pg: one(&["PGOOD", "PG", "PGD"]),
        vreg5: vreg5.filter(|_| up.iter().any(|n| n == "VIN" || n == "VDD")),
        vreg3: one(&["VREG3"]),
        off: one(&["OTHER_EN"]).filter(|_| up.iter().any(|n| n == "EN")).or_else(|| one(&["S3"])),
        refin: one(&["REFIN"]),
        vref: one(&["VREF"]).filter(|_| up.iter().any(|n| n == "REFIN")),
    })
}

/// The pin names of a two-output part as each output sees them; `None` for a part with one.
fn channels(up: &[String]) -> Option<[Vec<String>; 2]> {
    ["DRVH1", "DRVH2"].iter().all(|k| up.iter().any(|n| n == k)).then(|| {
        ["1", "2"].map(|c| {
            up.iter()
                .map(|n| match n.strip_suffix(['1', '2']) {
                    Some(b) if n.ends_with(c) => b.to_string(),
                    Some("EN") => "OTHER_EN".into(),
                    Some(b) if b != "VREF" => "OTHER".into(),
                    _ => n.clone(),
                })
                .collect()
        })
    })
}

/// What the bench measures, SI units.
#[derive(Clone, Debug, Default)]
struct Want {
    vref: f64,
    /// supply voltage of the tables, on every supply pin but the converter input
    vcc: f64,
    vin: f64,
    vout: f64,
    fsw: f64,
    /// enable to 95 % of the output
    ss95: f64,
    /// no soft-start time in the datasheet: 0.5 ms assumed and not measured
    ss_open: bool,
    toff_min: f64,
    /// (on, off) thresholds of the enable; `ven_high` where the datasheet gives only this high level
    ven: (f64, f64),
    ven_high: Option<f64>,
    uvlo: Option<(f64, f64)>,
    iq: Option<f64>,
    /// the supply current flows at the converter input
    iq_vin: bool,
    /// DRVH source, DRVH sink, DRVL source, DRVL sink
    rdrv: [Option<f64>; 4],
    /// DRVL off to DRVH on, DRVH off to DRVL on
    dead: [Option<f64>; 2],
    /// (current out of the pin, its voltage at the test, threshold across the low side)
    trip: Option<(f64, f64, f64)>,
    /// the threshold counts from the supply down to the TRIP pin, which sinks its current
    trip_top: bool,
    /// (reference output, its current limit)
    vref_out: Option<(f64, f64)>,
    /// (rising, falling), fractions of the reference
    pg: Option<(f64, f64)>,
    /// (output, current limit) of VREG5 or VREG, and of VREG3
    vreg: [Option<(f64, Option<f64>)>; 2],
    /// (current, forward voltage) of the boot switch
    boot: Option<(f64, f64)>,
    /// voltage mode: ramp amplitude, largest duty, gain-bandwidth and gain (V/V) of the error amplifier
    vmode: Option<(f64, f64, f64, f64)>,
    /// the datasheet gives only this least value of the largest duty
    dmax_min: Option<f64>,
    /// voltage across the high side at the peak current limit
    peak: Option<f64>,
    /// the enable is on this far below the supply
    en_low: bool,
}

fn bench(equiv: &Value, r: &Roles, w: &Want) -> Checks {
    let mut on: Vec<(usize, &str)> = r.gnd.iter().map(|&k| (k, "0")).collect();
    // supply pins fed from outside carry the supply; a VREG pin of the part makes its own
    let own = |k: usize| Some(k) == r.vreg5;
    let name = |k: usize| if own(k) { "vreg" } else if Some(k) == r.vin { "in" } else { "vcc" };
    for k in [r.vcc, r.vdrv] {
        on.push((k, name(k)));
    }
    on.extend([(r.fb, "fb"), (r.sw, "sw"), (r.boot, "bst"), (r.dh, "dh"), (r.dl, "dl")]);
    for (k, n) in [(r.vin, "in"), (r.en, "en"), (r.trip, "trip"), (r.pg, "pg"), (r.vreg5, "vreg"), (r.vreg3, "vreg3"), (r.off, "0"), (r.comp, "comp"), (r.refin, "refin"), (r.vref, "vref")] {
        if let Some(k) = k {
            on.push((k, n));
        }
    }
    let rig = Rig::new(equiv, r.n, &on);
    let supply = |vcc: f64| -> Vec<El> { vec![dc("VCC", vcc, "vcc"), dc("VIN", w.vin, "in"), res("RPG", 1e5, "pg", "pu"), dc("VPU", 5.0, "pu"), dc("VREFIN", w.vref, "refin")] };
    let rl = 0.005;
    let i_out = 10.0;
    let l = (w.vin - w.vout) * w.vout / w.vin / w.fsw / (0.3 * i_out);
    // the capacitor takes a fifth of the load current during the soft start, and 220 uF in voltage mode
    let cap = if w.vmode.is_some() { 2.2e-4 } else { 0.2 * i_out * w.ss95 / w.vout };
    let r_trip = w.trip.map_or(1e5, |(i, v, _)| v / i);
    // the TRIP resistor stands to ground, or to the supply
    let foot = if w.trip_top { name(r.vcc) } else { "0" };
    // the enable pin for a level: below the supply for a part whose enable is active low
    let vdd = if own(r.vcc) || r.vin == Some(r.vcc) { w.vin } else { w.vcc };
    let pin = |x: f64| if w.en_low { vdd - x } else { x };
    let en_on = pin(2.0 * w.ven.0);
    let power = || -> Vec<El> {
        vec![
            ("S1", "vswitch", json!({ "ron": rl, "roff": 1e7, "von": 2.5, "voff": 2.0 }), vec!["in", "sw", "dh", "sw"]),
            ("S2", "vswitch", json!({ "ron": rl, "roff": 1e7, "von": 2.5, "voff": 2.0 }), vec!["sw", "0", "dl", "0"]),
            ("D2", "diode", json!({ "is": 1e-9 }), vec!["0", "sw"]),
            ("L1", "ind", json!({ "l": l }), vec!["sw", "out"]),
            ("CB", "cap", json!({ "c": 1e-7 }), vec!["bst", "sw"]),
            res("RT", r_trip, "trip", foot),
            res("RGH", 200.0, "dh", "sw"),
        ]
    };
    let ratio = w.vout / w.vref;
    let start = 2e-5;
    let mut c = Checks::new();
    let step = 0.05 / w.fsw;
    // ---- the running converter
    let mut els = supply(w.vcc);
    els.extend(power());
    els.extend([
        pulse("VEN", "en", pin(0.0), en_on, start, 1e-7, 1.0),
        ("C1", "cap", json!({ "c": cap }), vec!["out", "esr"]),
        res("RE", if w.vmode.is_some() { 0.02 } else { 0.01 }, "esr", "0"),
        res("RL", w.vout / (0.5 * i_out), "out", "0"),
        res("R1", 1e4 * (ratio - 1.0) + 1e-3, "out", "fb"),
        res("R2", 1e4, "fb", "0"),
    ]);
    if let Some((ramp, ..)) = w.vmode {
        // an integrator that crosses at 3 kHz, under the corner of the output filter
        els.push(("CC", "cap", json!({ "c": w.vin / ramp / (2.0 * std::f64::consts::PI * 3e3 * (1e4 * (ratio - 1.0)).max(1e3)) }), vec!["comp", "fb"]));
    }
    let stop = start + 1.6 * w.ss95 + 60.0 / w.fsw;
    let t0 = stop - 40.0 / w.fsw;
    let run = rig.tran(&els, stop, step);
    let run = run.as_ref();
    let tail = |net: &str| -> Option<Vec<(f64, f64)>> { run.and_then(|x| Some(x.t.iter().zip(wave(x, net)?).filter(|(t, _)| **t >= t0).map(|(t, v)| (*t, *v)).collect())) };
    let gate = |x: &bs_engine::Waves| -> Option<Vec<f64>> { Some(wave(x, "dh")?.iter().zip(wave(x, "sw")?).map(|(a, b)| a - b).collect()) };
    let half = 0.5 * w.vcc;
    // constant on-time regulates the valley, an error amplifier the mean
    let fb = tail("fb").map(|v| if w.vmode.is_some() { v.iter().map(|x| x.1).sum::<f64>() / v.len() as f64 } else { v.iter().map(|x| x.1).fold(f64::INFINITY, f64::min) });
    put(&mut c, "reference", fb.map(|v| rel(v, w.vref)), LIM_REF);
    let ups = run.and_then(|x| {
        let g = gate(x)?;
        let mut u = Vec::new();
        let mut t = t0;
        while let Some(k) = cross(&x.t, &g, half, true, t) {
            u.push(k);
            t = k + 0.1 / w.fsw;
        }
        Some(u)
    });
    put(&mut c, "switching frequency", ups.as_ref().filter(|u| u.len() > 10).map(|u| rel((u.len() - 1) as f64 / (u[u.len() - 1] - u[0]), w.fsw)), LIM_FSW);
    if !w.ss_open {
        put(&mut c, "soft start", run.and_then(|x| cross(&x.t, wave(x, "fb")?, 0.95 * w.vref, true, start)).map(|t| rel(t - start, w.ss95)), LIM_SS);
    }
    let gap = |a: &str, b: &str| {
        run.and_then(|x| {
            let of = |n: &str| if n == "dh" { gate(x) } else { wave(x, n).cloned() };
            let (a, b) = (of(a)?, of(b)?);
            let t = cross(&x.t, &a, half, false, t0)?;
            Some(cross(&x.t, &b, half, true, t)? - t)
        })
    };
    for (d, a, b, name) in [(w.dead[0], "dl", "dh", "dead time before the high side"), (w.dead[1], "dh", "dl", "dead time before the low side")] {
        if let Some(d) = d {
            put(&mut c, name, gap(a, b).map(|g| rel(g, d)), LIM_DEAD);
        }
    }
    if let Some(x) = w.rdrv[0] {
        // the high side on, 200 ohm from DRVH to SW
        let got = run.and_then(|y| {
            let (d, s, b) = (wave(y, "dh")?, wave(y, "sw")?, wave(y, "bst")?);
            let mut q: Vec<f64> = (0..y.t.len()).filter(|&k| y.t[k] >= t0 && d[k] - s[k] > 0.8 * (b[k] - s[k]) && s[k] > 0.8 * w.vin).map(|k| (b[k] - d[k]) / (d[k] - s[k]) * 200.0).collect();
            q.sort_by(f64::total_cmp);
            q.get(q.len() / 2).copied()
        });
        put(&mut c, "DRVH source resistance", got.map(|g| rel(g, x)), LIM_RDRV);
    }
    // ---- the outputs at rest: enabled the low side is on, disabled both are off
    let still = |ven: f64, more: &[El]| {
        let mut e = supply(w.vcc);
        e.extend([dc("VEN", ven, "en"), dc("VFB", 1.03 * w.vref, "fb"), res("RSW", 1e-3, "sw", "0"), dc("VB", w.vcc, "bst"), res("RT", r_trip, "trip", "0")]);
        e.extend_from_slice(more);
        rig.op(&e)
    };
    let i = 0.05;
    for (k, ven, net, name) in [(1, en_on, "dh", "DRVH sink resistance"), (3, pin(0.0), "dl", "DRVL sink resistance")] {
        if let Some(x) = w.rdrv[k] {
            put(&mut c, name, still(ven, &[into("IT", i, net)]).and_then(|p| p.v(net)).map(|v| rel(v / i, x)), LIM_RDRV);
        }
    }
    if let Some(x) = w.rdrv[2] {
        let top = name(r.vdrv);
        put(&mut c, "DRVL source resistance", still(en_on, &[into("IT", -i, "dl")]).and_then(|p| Some(rel((p.v(top)? - p.v("dl")?) / i, x))), LIM_RDRV);
    }
    if let Some(q) = w.iq {
        let src = if name(r.vcc) == "vcc" && !w.iq_vin { "VCC" } else { "VIN" };
        put(&mut c, "supply current", still(en_on, &[]).and_then(|p| p.i(src)).map(|x| rel(x, q)), LIM_IQ);
    }
    if let Some((it, v, _)) = w.trip {
        put(&mut c, "TRIP current", still(en_on, &[]).and_then(|p| if w.trip_top { Some(p.v(foot)? - p.v("trip")?) } else { p.v("trip") }).map(|x| rel(x / (v / it), it)), LIM_TRIP);
    }
    if let Some((v, il)) = w.vref_out {
        put(&mut c, "VREF voltage", still(en_on, &[]).and_then(|p| p.v("vref")).map(|x| rel(x, v)), LIM_VREG);
        put(&mut c, "VREF current limit", still(en_on, &[dc("VR", 0.94 * v, "vref")]).and_then(|p| p.i("VR")).map(|x| rel(-x, il)), LIM_ILIM);
    }
    if let Some((i, v)) = w.boot {
        let mut e = supply(w.vcc);
        e.extend([dc("VEN", pin(0.0), "en"), dc("VFB", w.vref, "fb"), res("RSW", 1e-3, "sw", "0"), into("IB", -i, "bst"), res("RT", r_trip, "trip", "0")]);
        let top = name(r.vdrv);
        put(&mut c, "boot switch", rig.op(&e).and_then(|p| Some(rel(p.v(top)? - p.v("bst")?, v))), LIM_BOOT);
    }
    for (k, net, names) in [(0, "vreg", ["VREG5 voltage", "VREG5 current limit"]), (1, "vreg3", ["VREG3 voltage", "VREG3 current limit"])] {
        if let Some((v, il)) = w.vreg[k] {
            put(&mut c, names[0], still(pin(0.0), &[]).and_then(|p| p.v(net)).map(|x| rel(x, v)), LIM_VREG);
            if let Some(il) = il {
                put(&mut c, names[1], still(pin(0.0), &[dc("VR", 0.9 * v, net)]).and_then(|p| p.i("VR")).map(|x| rel(-x, il)), LIM_ILIM);
            }
        }
    }
    // ---- does it switch? the feedback held at half the reference, which the soft start passes at half its time
    let lock = if name(r.vcc) == "in" { ("VIN", "in") } else { ("VCC", "vcc") };
    let runs = |ven: f64, vcc: El| {
        let mut e = supply(w.vcc);
        e.retain(|x| x.0 != lock.0);
        let vfall = vcc.1 == "vpulse";
        e.extend([vcc, dc("VEN", ven, "en"), dc("VFB", 0.5 * w.vref, "fb"), res("RSW", 1e-3, "sw", "0"), dc("VB", w.vcc, "bst"), res("RT", r_trip, "trip", "0")]);
        let stop = if vfall { 1.6 * w.ss95 } else { 0.8 * w.ss95 };
        rig.tran(&e, stop, 2.0 * step).and_then(|x| {
            let g = wave(&x, "dh")?;
            Some((0..g.len()).any(|k| x.t[k] > stop - 0.1 * w.ss95 && g[k] > 0.4 * w.vcc))
        })
    };
    let full = if lock.0 == "VIN" { w.vin } else { w.vcc };
    let at = |x: f64| runs(pin(x), dc(lock.0, full, lock.1));
    if r.en.is_some() {
        let ok = match w.ven_high {
            Some(v) => at(v) == Some(true) && at(0.0) == Some(false),
            None => at(1.05 * w.ven.0) == Some(true) && at(0.95 * w.ven.0) == Some(false),
        };
        put(&mut c, "enable threshold", Some(if ok { 0.05 } else { 1.0 }), LIM_EN);
    }
    if let (Some((up, down)), false) = (w.uvlo, own(r.vcc)) {
        // an enable counted from the supply goes with it: held at ground
        let en_on = if w.en_low { 0.0 } else { en_on };
        let on = |v: f64| runs(en_on, dc(lock.0, v, lock.1));
        let fall = |v: f64| runs(en_on, pulse(lock.0, lock.1, full, v, 0.8 * w.ss95, 1e-6, 1.0));
        let ok = on(1.01 * up) == Some(true) && on(0.99 * up) == Some(false) && fall(1.01 * down) == Some(true) && fall(0.99 * down) == Some(false);
        put(&mut c, "undervoltage lockout", Some(if ok { 0.01 } else { 1.0 }), 2.0 * LIM_UVLO);
    }
    if let Some(v) = w.peak {
        // the output held at a fifth of its value and the feedback low: the duty is wide open and the limit ends each pulse
        let mut e = supply(w.vcc);
        e.extend(power());
        e.retain(|x| x.0 != "S1");
        e.push(("S1", "vswitch", json!({ "ron": v / i_out, "roff": 1e7, "von": 2.5, "voff": 2.0 }), vec!["in", "sw", "dh", "sw"]));
        e.extend([dc("VEN", en_on, "en"), dc("VO", 0.2 * w.vout, "out"), dc("VFB", 0.2 * w.vref, "fb")]);
        let stop = 0.4 * w.ss95 + 80.0 / w.fsw;
        let got = rig.tran(&e, stop, 0.2 * step).and_then(|x| {
            let i = &x.series.iter().find(|s| s.name.eq_ignore_ascii_case("I(L1)"))?.values;
            Some((0..i.len()).filter(|&k| x.t[k] > stop - 20.0 / w.fsw).map(|k| i[k].abs()).fold(0.0, f64::max))
        });
        put(&mut c, "peak current limit", got.map(|g| rel(g, i_out)), LIM_ILIM);
    }
    if let Some((_, dmax, gbw, _)) = w.vmode {
        // the feedback low and no inductor: every pulse runs to the largest duty
        let mut e = supply(w.vcc);
        e.extend(power());
        // and no load at the gate: it would empty the boot capacitor, which the short off time cannot fill again
        e.retain(|x| x.0 != "L1" && x.0 != "RGH");
        e.extend([dc("VEN", en_on, "en"), dc("VFB", 0.2 * w.vref, "fb"), res("RSW", 1e3, "sw", "0")]);
        let stop = 0.5 * w.ss95 + 20.0 / w.fsw;
        let got = rig.tran(&e, stop, 0.2 * step).and_then(|x| {
            let g = gate(&x)?;
            let a = cross(&x.t, &g, half, true, stop - 10.0 / w.fsw)?;
            let b = cross(&x.t, &g, half, false, a)?;
            Some((b - a) * w.fsw)
        });
        match w.dmax_min {
            Some(x) => put(&mut c, "largest duty", got.map(|g| at_least(g, x)), LIM_BOUND),
            None => put(&mut c, "largest duty", got.map(|g| rel(g, dmax)), LIM_FSW),
        }
        // the amplifier: COMP climbs with 2 pi GBW times the step at the feedback
        let (t, d) = (1.5 * w.ss95, 0.02 * w.vref);
        let mut e = supply(w.vcc);
        e.extend([dc("VEN", en_on, "en"), pulse("VFB", "fb", 1.02 * w.vref, w.vref - d, t, 1e-9, 1.0), res("RSW", 1e-3, "sw", "0"), dc("VB", w.vcc, "bst")]);
        let ramp = 1.0 / (2.0 * std::f64::consts::PI * gbw * d);
        let got = rig.tran(&e, t + 3.0 * ramp, 0.02 * ramp).and_then(|x| {
            let v = wave(&x, "comp")?;
            Some(1.0 / (cross(&x.t, v, 1.5, true, t)? - cross(&x.t, v, 0.5, true, t)?) / (2.0 * std::f64::consts::PI * d))
        });
        put(&mut c, "gain-bandwidth", got.map(|g| rel(g, gbw)), LIM_SS);
    }
    if let Some((_, _, v)) = w.trip {
        // the output held at a fifth of its value and the feedback low: the current climbs until its valley is the limit
        let mut e = supply(w.vcc);
        e.extend(power());
        e.retain(|x| x.0 != "S2");
        e.push(("S2", "vswitch", json!({ "ron": v / i_out, "roff": 1e7, "von": 2.5, "voff": 2.0 }), vec!["sw", "0", "dl", "0"]));
        e.extend([dc("VEN", en_on, "en"), dc("VO", 0.2 * w.vout, "out"), dc("VFB", 0.2 * w.vref, "fb")]);
        let stop = 0.4 * w.ss95 + 80.0 / w.fsw;
        let got = rig.tran(&e, stop, step).and_then(|x| {
            let i = &x.series.iter().find(|s| s.name.eq_ignore_ascii_case("I(L1)"))?.values;
            Some((0..i.len()).filter(|&k| x.t[k] > stop - 20.0 / w.fsw).map(|k| i[k].abs()).fold(f64::INFINITY, f64::min))
        });
        put(&mut c, "valley current limit", got.map(|g| rel(g, i_out)), LIM_ILIM);
    }
    if let Some((up, down)) = w.pg {
        let t = 2e-3;
        let mut e = supply(w.vcc);
        e.extend([dc("VEN", en_on, "en"), pulse("VFB", "fb", 0.8 * w.vref, 1.04 * w.vref, 0.0, t, 1e-3 * t), res("RSW", 1e-3, "sw", "0"), dc("VB", w.vcc, "bst"), res("RT", r_trip, "trip", "0")]);
        let got = rig.tran(&e, 2.01 * t, t / 1000.0).and_then(|x| {
            let (f, p) = (wave(&x, "fb")?, wave(&x, "pg")?);
            let a = cross(&x.t, p, 2.5, true, 0.0)?;
            let b = cross(&x.t, p, 2.5, false, a)?;
            Some((super::bench::at(&x.t, f, a)? / w.vref, super::bench::at(&x.t, f, b)? / w.vref))
        });
        put(&mut c, "power good rising", got.map(|g| rel(g.0, up)), LIM_PG);
        put(&mut c, "power good falling", got.map(|g| rel(g.1, down)), LIM_PG);
    }
    c
}

/// One output: its units, the nodes with the pins, what the bench needs, and the texts.
struct Built {
    units: Vec<Value>,
    nodes: usize,
    r: Roles,
    w: Want,
    used: Vec<&'static str>,
    figs: Vec<String>,
}

/// Figures: `vref`, `fsw` at `b_vin` to `b_vout`, or `ton_ref` there; `ss95`, `toff_min`, `ton_min`, `ven` and `ven_off` or
/// `ven_min`, `uvlo_on`, `uvlo_off`, `iq`, `r_dh_src` ... `r_dl_snk`, `dt_h`, `dt_l`, `i_trip` with `vocl` at `v_trip`, `pg_on`,
/// `pg_off`, `vreg5`, `ilim_vreg5`, `vreg3`, `ilim_vreg3`, `boot_i`, `boot_v`. The keys with a `2` belong to the second output.
fn build(up: &[String], f: &PartFacts, ch: usize, shared: bool) -> Option<Built> {
    let r = roles(up)?;
    let mut used: Vec<&'static str> = Vec::new();
    let second = |a: &'static str, b: &'static str| -> &'static str { if ch == 2 && f.v(b).is_some() { b } else { a } };
    let mut v = |k: &'static str| {
        let x = f.v(k);
        if x.is_some() && !used.contains(&k) {
            used.push(k);
        }
        x
    };
    let vref = v("vref")?;
    let (vin, vout) = (v("b_vin")?, v(second("b_vout", "b_vout2"))?);
    let fsw = match v(second("ton_ref", "ton_ref2")) {
        Some(t) => vout / vin / t,
        None => v(second("fsw", "fsw2"))?,
    };
    let ven_min = v("ven_min");
    let dmax_min = v("dmax_min");
    let von = v("ven").or(ven_min.map(|x| INSIDE * x)).unwrap_or(1.2);
    let voff = v("ven_off").unwrap_or(0.92 * von);
    let w = Want {
        vref,
        vcc: v("vcc_nom")?,
        vin,
        vout,
        fsw,
        ss95: v("ss95").unwrap_or(5e-4),
        ss_open: f.v("ss95").is_none(),
        toff_min: v("toff_min").unwrap_or(2e-7),
        ven: (von, voff),
        ven_high: ven_min,
        uvlo: v("uvlo_on").zip(v("uvlo_off")),
        iq: v("iq"),
        iq_vin: v("iq_vin").is_some_and(|x| x > 0.5),
        rdrv: [v("r_dh_src"), v("r_dh_snk"), v("r_dl_src"), v("r_dl_snk")],
        dead: [v("dt_h"), v("dt_l")],
        trip: r.trip.and(v("i_trip").zip(v("v_trip")).zip(v("vocl")).map(|((a, b), c)| (a, b, c))),
        trip_top: v("trip_top").is_some_and(|x| x > 0.5),
        vref_out: r.vref.and(v("vref_o").zip(v("ilim_vref_o"))),
        pg: r.pg.and(v("pg_on").zip(v("pg_off"))),
        vreg: [r.vreg5.and(v("vreg5")).map(|x| (x, v("ilim_vreg5"))), r.vreg3.and(v("vreg3")).map(|x| (x, v("ilim_vreg3")))],
        boot: v("boot_i").zip(v("boot_v")),
        vmode: r.comp.and(v("vramp").zip(v("dmax").or(dmax_min.map(|x| x / INSIDE))).zip(v("gbw")).zip(v("aol_db")).map(|(((a, b), c), d)| (a, b, c, 10f64.powf(d / 20.0)))),
        dmax_min,
        peak: v("vds_peak"),
        en_low: v("en_vdd").is_some_and(|x| x > 0.5),
    };
    // a part with both modes runs in the constant on-time one: COMP tied to its supply
    if r.comp.is_some() && w.vmode.is_none() && f.v("dcap").is_none() {
        return None;
    }
    let gnd = r.gnd[0];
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
    // the enable: 1.25 V at its on level, 1.15 V at its off level; a part without the pin is always on
    let e = node();
    match r.en {
        Some(en) if w.en_low => {
            units.push(src(e, gnd, format!("1.25+(v(2,3)-{von})*{}", 0.1 / (von - voff)), &[r.vcc, en]));
            units.push(load(en, r.vcc, 1e7));
        }
        Some(en) => {
            units.push(src(e, gnd, format!("1.25+(v(2,1)-{von})*{}", 0.1 / (von - voff)), &[en]));
            units.push(load(en, gnd, 1e7));
        }
        None => units.push(src(e, gnd, "3".into(), &[])),
    }
    units.push(cur(r.vcc, e, "-1e-6*v(0,1)".into(), &[]));
    // the feedback, raised over the reference while the low side carries more than the limit
    let a = node();
    // with a reference input the block's own reference is only its soft start: the feedback counts from the input
    let fb = if r.refin.is_some() { format!("v(2,1)-v(5,1)+{vref}") } else { "v(2,1)".into() };
    let refin = r.refin.unwrap_or(gnd);
    if let Some(k) = r.refin {
        units.push(load(k, gnd, 1e9));
    }
    if let (Some(k), Some((x, il))) = (r.vref, w.vref_out) {
        units.push(cur(r.vcc, k, format!("limit({x}-v(1,2),0,{il})"), &[gnd]));
        units.push(load(k, gnd, 1e8));
    }
    if let (Some(t), Some((it, vt, vocl))) = (r.trip, w.trip) {
        let level = if w.trip_top {
            units.push(cur(t, gnd, format!("{it}*limit(v(0,1)/0.1,0,1)"), &[]));
            "v(6,4)"
        } else {
            units.push(cur(r.vcc, t, format!("{it}*limit(v(0,1)/0.1,0,1)"), &[]));
            "v(4,1)"
        };
        units.push(load(t, if w.trip_top { r.vcc } else { gnd }, 1e9));
        units.push(src(a, gnd, format!("{fb}+{}*limit((v(1,3)-{level}*{})*1000,0,1)", 1.5 * vref, vocl / vt), &[r.fb, r.sw, t, refin, r.vcc]));
    } else if w.vmode.is_none() {
        units.push(src(a, gnd, fb.replace("v(5,1)", "v(3,1)"), &[r.fb, refin]));
    }
    units.push(load(r.fb, gnd, 1e9));
    let (gh, gl) = (node(), node());
    let mut p = json!({ "vref": vref, "fsw": fsw, "ton_auto": 1, "ton": v("ton_min").unwrap_or(5e-8), "toff_min": w.toff_min, "ss_time": w.ss95 / 0.95,
        "deadtime": w.dead[0].unwrap_or(2e-8), "dt_lo": w.dead[1].unwrap_or(2e-8), "gate_drive": 10, "vclamp": 1000, "iq": 0 });
    if let Some((on, off)) = w.uvlo {
        p["uvlo_on"] = json!(on);
        p["uvlo_off"] = json!(off);
    }
    let mut map = vec![r.vcc, gnd, a, node(), node(), node(), node(), e, node(), r.sw, r.boot, gh, gl];
    let mut variant = "cot";
    let mut rest = vec![map[3], map[5]];
    if let (Some((ramp, dmax, gbw, gain)), Some(k)) = (w.vmode, r.comp) {
        variant = "vmode";
        // the amplifier: 20 mS into the capacitor that gives the gain-bandwidth
        let gm = 0.02;
        p["ton_auto"] = json!(0);
        p["vramp"] = json!(ramp);
        p["dmax"] = json!(dmax);
        p["ea_gm"] = json!(gm);
        p["ea_gain"] = json!(gain);
        units.push(json!({ "type": "cap", "p": { "c": gm / (2.0 * std::f64::consts::PI * gbw) }, "pins": [k, gnd] }));
        // the node of the raised feedback stays: the block reads the pin itself
        units.push(load(a, gnd, 1e8));
        rest[0] = map[3];
        map[2] = r.fb;
        map[3] = k;
        p["cs_limit"] = json!(w.peak.unwrap_or(1e3));
        if w.peak.is_some() {
            units.push(src(map[4], gnd, "max(v(2,3),0)".into(), &[r.vin.unwrap_or(r.vcc), r.sw]));
        }
        p["blanking"] = json!(v("blank").unwrap_or(1e-7));
    }
    // two switches per output: one to its supply, one to its return, never both on
    let [hs, hk, ls, lk] = w.rdrv.map(|x| x.unwrap_or(2.0));
    for (g, pin, top, low, rs, rk) in [(gh, r.dh, r.boot, r.sw, hs, hk), (gl, r.dl, r.vdrv, gnd, ls, lk)] {
        units.push(json!({ "type": "vswitch", "p": { "von": 2.4, "voff": 2.2, "ron": rs, "roff": 1e9 }, "pins": [top, pin, g, low] }));
        units.push(json!({ "type": "vswitch", "p": { "von": 1.8, "voff": 2.0, "ron": rk, "roff": 1e9 }, "pins": [pin, low, g, low] }));
    }
    let (bi, bv) = w.boot.unwrap_or((0.01, 0.1));
    units.push(cur(r.vdrv, r.boot, format!("max(v(0,1),0)*{}", bi / bv), &[]));
    if let (Some(k), Some((on, off))) = (r.pg, w.pg) {
        // the comparator reads the feedback; the switch lets go above the threshold
        let (th, q) = (node(), node());
        units.push(src(th, gnd, format!("{}", 0.5 * (on + off) * vref), &[]));
        units.push(json!({ "type": "comparator", "p": { "hyst": (on - off) * vref, "iq": 0 }, "pins": [r.fb, th, q, r.vcc, gnd] }));
        units.push(json!({ "type": "vswitch", "p": { "von": 0.6, "voff": 1.0, "ron": 50, "roff": 1e9 }, "pins": [k, gnd, q, gnd] }));
    }
    if shared {
        let inp = r.vin.unwrap_or(r.vcc);
        for (k, x) in [(r.vreg5, w.vreg[0]), (r.vreg3, w.vreg[1])] {
            if let (Some(k), Some((v, il))) = (k, x) {
                units.push(json!({ "type": "ldo", "variant": "fixed3", "p": { "vset": v, "ilim": il.unwrap_or(0.1), "vdo": 0.3, "iq": 0, "rdis": 1e8 }, "pins": [inp, gnd, k] }));
            }
        }
        if let Some(q) = w.iq {
            let k = if Some(r.vcc) == r.vreg5 || w.iq_vin { inp } else { r.vcc };
            units.push(cur(k, gnd, format!("{q}*limit(v(0,1),0,1)"), &[]));
        }
        for &k in &r.gnd[1..] {
            units.push(load(gnd, k, 1e-3));
        }
    }
    units.insert(0, json!({ "type": "pwmctl", "variant": variant, "p": p, "pins": map }));
    // nodes of the block that nothing outside drives
    for &k in &rest {
        units.push(load(k, gnd, 1e8));
    }
    let mut figs = vec![if r.refin.is_some() { "output follows REFIN".to_string() } else { format!("reference {} V", n3(vref)) }, format!("{} kHz {}", n3(fsw / 1e3), if w.vmode.is_some() { "voltage mode" } else { "constant on-time" })];
    if let Some((ramp, dmax, gbw, _)) = w.vmode {
        figs.push(format!("ramp {}, duty up to {} %", mv(ramp), n3(dmax * 100.0)));
        figs.push(format!("error amplifier {} MHz", n3(gbw / 1e6)));
    }
    if let Some(x) = w.peak {
        figs.push(format!("peak limit {} across the high side", mv(x)));
    }
    if let Some((it, vt, vo)) = w.trip {
        figs.push(if w.trip_top { format!("valley limit at the voltage across the CS resistor, {} into CS", amp(it)) } else { format!("valley limit TRIP voltage / {} with {} from TRIP", n3(vt / vo), amp(it)) });
    }
    if !w.ss_open {
        figs.push(format!("soft start {}", dur(w.ss95)));
    }
    if let Some((on, off)) = w.uvlo {
        figs.push(format!("lockout {} V and {} V", n3(on), n3(off)));
    }
    for (x, t) in w.rdrv.iter().zip(["DRVH source", "DRVH sink", "DRVL source", "DRVL sink"]) {
        if let Some(x) = x {
            figs.push(format!("{t} {}", ohm(*x)));
        }
    }
    for (x, t) in w.vreg.iter().zip(["VREG5", "VREG3"]) {
        if let Some((v, _)) = x {
            figs.push(format!("{t} {} V", n3(*v)));
        }
    }
    Some(Built { units, nodes, r, w, used, figs })
}

/// What a pin the record leaves open does.
fn open_function(name: &str) -> Option<&'static str> {
    Some(match name {
        "TRAN" => "transient setting",
        "TONSEL" | "RF" => "frequency setting",
        "SLEW" => "slew setting",
        "COMP1" | "COMP2" => "current-mode operation",
        "EN3" | "EN5" => "regulator enables",
        "MODE" | "SKIPSEL" | "SKIP" => "light-load mode",
        "VCLK" => "clock output",
        "VO1" | "VO2" | "VOUT" | "VOUT1" | "VOUT2" => "output sense pin",
        "VREF2" | "VREF" => "reference output",
        _ => return None,
    })
}

pub(super) fn fit_controller(job: &EquivJob, pins: &[String], f: &PartFacts) -> Option<EquivOut> {
    let up = upins(pins);
    let halves = match channels(&up) {
        Some([a, b]) => vec![build(&a, f, 1, true)?, build(&b, f, 2, false)?],
        None => vec![build(&up, f, 1, true)?],
    };
    let n = up.len();
    let mut units: Vec<Value> = Vec::new();
    let mut nodes = n;
    for h in &halves {
        let shift = nodes - n;
        for u in &h.units {
            let mut u = u.clone();
            for p in u["pins"].as_array_mut()? {
                let k = p.as_u64()? as usize;
                if k >= n {
                    *p = json!(k + shift);
                }
            }
            units.push(u);
        }
        nodes += h.nodes - n;
    }
    // the termination output of a memory supply
    let mut g = f.clone();
    g.values.insert("vin_nom".into(), f.v("vcc_nom")?);
    let term = f.v("k_out").and_then(|_| super::terminator::build(&up, &g));
    if let Some(t) = &term {
        let shift = nodes - n;
        for u in &t.units {
            let mut u = u.clone();
            for p in u["pins"].as_array_mut()? {
                let k = p.as_u64()? as usize;
                if k >= n {
                    *p = json!(k + shift);
                }
            }
            units.push(u);
        }
        nodes += t.nodes - n;
    }
    let equiv = json!({ "type": "multi", "nodes": nodes - n, "p": {}, "units": units });
    let mut checks: Checks = halves.iter().flat_map(|h| bench(&equiv, &h.r, &h.w)).collect();
    let mut used = halves[0].used.clone();
    if let Some(t) = &term {
        checks.extend(t.bench(&equiv));
        used.extend(t.used.iter().filter(|k| f.v(k).is_some()));
    }
    let used = &used;
    let mut user = HowText::datasheet(&job.mpn, &f.doc, &f.pages(used));
    if halves.len() > 1 {
        user.figure("two outputs");
    }
    for t in &halves[0].figs {
        user.figure(t.clone());
    }
    if halves[0].w.ss_open {
        user.assumed("soft start 0.5 ms");
    }
    let mut open = vec!["light-load mode", "overvoltage and undervoltage protection"];
    for w in up.iter().filter_map(|n| open_function(n)) {
        if !open.contains(&w) {
            open.push(w);
        }
    }
    let mut texts: Vec<String> = halves.iter().map(|h| h.figs.join("; ")).collect();
    if let Some(t) = &term {
        user.figures.insert(1, "termination output at half".into());
        texts[0].push_str(&format!("; termination: {}", t.figs.join("; ")));
    }
    let detail = format!(
        "built from datasheet values ({}) for a synchronous step-down controller (pwmctl block): {}; not modelled: {}{}",
        doc_text(f, used),
        texts.join("; second output: "),
        open.join(", "),
        missing_text(&f.missing)
    );
    for w in open {
        user.not_modelled(w);
    }
    Some(make(job, "datasheet-controller", equiv, &checks, user, detail, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PINS: &str = "EN TRAN SW VBST DRVH DRVL PGOOD VFB TRIP V5IN GND";

    fn facts_of() -> PartFacts {
        let rows = [
            ("vref", 0.6), ("vcc_nom", 5.0), ("b_vin", 8.0), ("b_vout", 1.1), ("fsw", 340e3), ("ss95", 0.9e-3), ("toff_min", 260e-9), ("ton_min", 86e-9), ("ven_min", 1.8), ("uvlo_on", 4.38), ("uvlo_off", 3.93),
            ("iq", 320e-6), ("r_dh_src", 1.5), ("r_dh_snk", 0.7), ("r_dl_src", 1.0), ("r_dl_snk", 0.5), ("dt_h", 22e-9), ("dt_l", 17e-9), ("i_trip", 1e-5), ("v_trip", 1.6), ("vocl", 0.2), ("pg_on", 0.95), ("pg_off", 0.9),
            ("boot_i", 0.01), ("boot_v", 0.1),
        ];
        PartFacts { family: "controller".into(), doc: "ti/X.pdf".into(), values: rows.iter().map(|(k, v)| (k.to_string(), *v)).collect(), ..Default::default() }
    }

    fn record(f: &PartFacts) -> (Value, Built) {
        let up: Vec<String> = PINS.split(' ').map(String::from).collect();
        let b = build(&up, f, 1, true).unwrap();
        (json!({ "type": "multi", "nodes": b.nodes - b.r.n, "p": {}, "units": b.units.clone() }), b)
    }

    #[test]
    fn the_bench_finds_a_wrong_figure() {
        let good = facts_of();
        let (e, b) = record(&good);
        let c = bench(&e, &b.r, &b.w);
        for x in &c {
            println!("{} {:.3}", x.0, x.1 / x.2);
        }
        assert!(c.len() == 17 && c.iter().all(|x| x.1 <= x.2), "{c:?}");
        // a record built from another figure, measured against the right one
        for (k, v, name) in [
            ("vref", 0.62, "reference"), ("fsw", 400e3, "switching frequency"), ("ss95", 1.3e-3, "soft start"), ("ven_min", 2.4, "enable threshold"), ("uvlo_on", 4.6, "undervoltage lockout"), ("uvlo_off", 3.7, "undervoltage lockout"),
            ("iq", 600e-6, "supply current"), ("r_dh_src", 2.0, "DRVH source resistance"), ("r_dh_snk", 1.0, "DRVH sink resistance"), ("r_dl_src", 1.4, "DRVL source resistance"), ("r_dl_snk", 0.8, "DRVL sink resistance"),
            ("dt_h", 40e-9, "dead time before the high side"), ("dt_l", 40e-9, "dead time before the low side"), ("i_trip", 1.3e-5, "TRIP current"), ("vocl", 0.3, "valley current limit"), ("pg_on", 0.98, "power good rising"),
            ("pg_off", 0.86, "power good falling"), ("boot_v", 0.2, "boot switch"),
        ] {
            let mut f = facts_of();
            f.values.insert(k.into(), v);
            let c = bench(&record(&f).0, &b.r, &b.w);
            assert!(c.iter().any(|x| x.0 == name && x.1 > x.2), "{k} {name}: {c:?}");
        }
    }

    #[test]
    fn the_bench_finds_a_wrong_figure_in_voltage_mode() {
        let up: Vec<String> = "BOOT COMP EN FB GND HDRV LDRV SW VDD".split(' ').map(String::from).collect();
        let of = |change: Option<(&str, f64)>| {
            let mut f = facts_of();
            f.values.retain(|k, _| !["fsw", "ven_min", "i_trip", "toff_min", "ton_min", "pg_on", "pg_off"].contains(&k.as_str()));
            for (k, v) in [("b_vin", 5.0), ("fsw", 600e3), ("ss95", 3.8e-3), ("ven", 1.2), ("en_vdd", 1.0), ("uvlo_on", 2.05), ("uvlo_off", 1.92), ("vramp", 0.87), ("dmax", 0.95), ("gbw", 1e7), ("aol_db", 85.0), ("vds_peak", 0.18)] {
                f.values.insert(k.into(), v);
            }
            if let Some((k, v)) = change {
                f.values.insert(k.into(), v);
            }
            build(&up, &f, 1, true).unwrap()
        };
        let rec = |b: &Built| json!({ "type": "multi", "nodes": b.nodes - b.r.n, "p": {}, "units": b.units.clone() });
        let b = of(None);
        let c = bench(&rec(&b), &b.r, &b.w);
        assert!(c.len() >= 15 && c.iter().all(|x| x.1 <= x.2), "{c:?}");
        for (k, v, name) in [("vref", 0.62, "reference"), ("fsw", 700e3, "switching frequency"), ("dmax", 0.85, "largest duty"), ("gbw", 5e6, "gain-bandwidth"), ("vds_peak", 0.25, "peak current limit"), ("ven", 1.5, "enable threshold"), ("uvlo_on", 2.2, "undervoltage lockout")] {
            let c = bench(&rec(&of(Some((k, v)))), &b.r, &b.w);
            assert!(c.iter().any(|x| x.0 == name && x.1 > x.2), "{k} {name}: {c:?}");
        }
    }

    #[test]
    fn every_controller_read_from_a_pdf_meets_its_datasheet_in_the_engine() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/model-index/encrypted_figures.json");
        let j: Value = serde_json::from_str(&std::fs::read_to_string(path).expect("figures file")).expect("json");
        let (mut n, mut bad) = (0, Vec::new());
        for g in j["groups"].as_array().unwrap().iter().filter(|g| g["family"] == "controller") {
            for (id, p) in g["parts"].as_object().unwrap() {
                let mpn = p["mpn"].as_str().unwrap();
                let job = EquivJob { id: id.clone(), mpn: mpn.into(), kind: "regulator".into(), path: std::path::PathBuf::from("x.lib"), line: 1, native_only: false, mode: "encrypted".into() };
                let pins: Vec<String> = p["pins"].as_str().unwrap().split(' ').map(String::from).collect();
                let o = fit_controller(&job, &pins, facts().get(id).unwrap()).unwrap_or_else(|| panic!("{mpn}: no record"));
                n += 1;
                assert!(super::super::nodes_match(o.equiv.as_ref().unwrap(), pins.len()), "{mpn}: {}", o.equiv.as_ref().unwrap());
                super::super::note_checked(id, &o, &mut bad);
                super::super::note_text(&o, &mut bad);
            }
        }
        assert!(bad.is_empty(), "{} of {n} out of limit:\n{}", bad.len(), bad.join("\n"));
    }
}
