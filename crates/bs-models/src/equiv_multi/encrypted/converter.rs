//! Switching regulators with the switch inside, built from datasheet values.
//!
//! | figures | record |
//! |---|---|
//! | step-down, low-side switch inside | `buckic` `sync` |
//! | step-down, external diode | `buckic` `async`, or `module` when the part has a power-good pin |
//! | module, inductor inside | `buckic` `sync` and the inductor from SW to VOUT in a `multi` |
//! | module that holds the upper resistor of its divider | the same with that resistor from the sense pin to VADJ |
//! | module whose output is a multiple of a control pin (VCON) | the feedback moved by that pin, and the reference output VREF |
//! | two step-down converters on one input | the step-down record once per output |
//! | step-up, low-side switch | `boostic` `async` in a `multi`: the enable scaled to the block's 1.2 V, the rest of the supply current |
//!
//! An LED driver regulates the voltage on its current-sense pin in the same way. Where a pin sets that voltage (`IADJ`), the
//! record moves the feedback by the difference between the set point and the block's reference ([`Adjust`]).
//!
//! The step-down record is averaged: SW carries the mean voltage, the output the right value without the switching ripple.
//! The step-up record switches at the datasheet frequency. Compensation, soft-start, frequency and mode pins stay open and
//! are named in the text. Two figures of a step-down part are stored and not measured, and the text says so: the switching
//! frequency, which the averaged form does not use, and a module's inductor value.
//!
//! As for the linear regulators every figure is measured on the finished record in the live engine ([`bench_buck`],
//! [`bench_boost`]); the converter stands in a circuit of its own kind there, with inductor, capacitor and divider.

use super::ldo::{bench_circuit, El, Point};
use super::*;
use bs_engine::Waves;

const LIM_REF: f64 = 0.01;
const LIM_SS: f64 = 0.20;
const LIM_FSW: f64 = 0.02;
/// Enable threshold: 10 %, as for the linear regulators.
const LIM_VEN: f64 = 0.10;

/// A pin name without its numbers: `VIN_0`, `VIN1`, `VIN2_1` -> `VIN`; `VREG5` -> `VREG`.
fn base(n: &str) -> &str {
    n.trim_end_matches(|c: char| c.is_ascii_digit() || c == '_')
}

/// What a pin the record leaves open does, as the user text names it.
fn open_function(name: &str) -> Option<&'static str> {
    Some(match base(name) {
        "COMP" => "compensation",
        "SS" | "SS_TR" | "SS_TRK" | "SOFTSTART" => "soft-start pin",
        "RT" | "RT_CLK" | "RT/SYNC" | "RF" | "FREQ" => "frequency setting",
        "SYNC" | "SYNC_OUT" | "SYNC_FSEL" => "synchronisation",
        "BIAS" => "bias supply",
        "MODE_DATA" | "MODE" | "FPWM" | "VSET_MODE" | "MODE_SCONF" | "MSEL" => "mode pin",
        "TRIP" | "ILIM" | "RCL" | "CURRENT_ADJ" => "current-limit setting",
        "HICCUP" => "hiccup setting",
        "STSEL" => "soft-start pin",
        "VG" => "gate drive supply",
        "VREG" | "VCC" | "BP" => "internal supply output",
        "ADDR" | "ALERT" | "SDA" | "SCL" => "PMBus",
        "VO" | "VOS" => "output sense pin",
        "VDD" | "AVIN" => "control supply",
        "VLDOIN" => "auxiliary supply",
        "SD_N_SS" | "SDB_SS" => "shutdown pin",
        "DELAY" => "flag delay",
        "ERROR_FLAG" | "FLAG" => "error flag",
        "VSEL" => "output select",
        "PDIM" => "dimming input",
        "TSENSE" => "thermal foldback",
        _ => return None,
    })
}

/// Pins of a converter by role; the first pin of a list is the one the block uses, the others are tied to it.
#[derive(Clone, Debug, Default)]
struct Roles {
    n: usize,
    vin: Vec<usize>,
    sw: Vec<usize>,
    gnd: Vec<usize>,
    fb: usize,
    /// a module's output, behind its inductor
    out: Vec<usize>,
    en: Option<usize>,
    /// enable active low
    en_low: bool,
    bst: Option<usize>,
    pg: Option<usize>,
    /// a separate control supply next to the power input
    ctl: Option<usize>,
    /// sets the feedback voltage in regulation
    adj: Option<usize>,
    /// output sense pin of a module, the upper end of its own divider resistor
    sense: Option<usize>,
    /// control voltage of a module whose output is a multiple of it, and its reference output
    vcon: Option<usize>,
    vref_out: Option<usize>,
    /// enable of the other converter of a dual part: off at the bench
    off: Option<usize>,
}

/// The analog adjust pin of an LED driver: the feedback regulates at V(pin) / `ratio` with the pin counted up to `clamp`;
/// the pin itself draws current along the line through its two datasheet points (`pts`: volts, amperes).
#[derive(Clone, Copy, Debug)]
struct Adjust {
    ratio: f64,
    clamp: f64,
    pts: [(f64, f64); 2],
    /// the pin voltage and the feedback voltage of a further row of the table
    row: (f64, f64),
}

impl Adjust {
    fn of(f: &PartFacts) -> Option<Adjust> {
        let v = |k: &str| f.v(k);
        Some(Adjust { ratio: v("adj_ratio")?, clamp: v("adj_v1")?, pts: [(v("adj_v1")?, v("adj_i1")?), (v("adj_v2")?, v("adj_i2")?)], row: (v("adj_row")?, v("vref_row")?) })
    }
}

fn roles(up: &[String], module: bool) -> Option<Roles> {
    let all = |names: &[&str]| -> Vec<usize> { up.iter().enumerate().filter(|(_, n)| names.contains(&base(n))).map(|(i, _)| i).collect() };
    let one = |names: &[&str]| names.iter().find_map(|a| up.iter().position(|n| n == a));
    let mut vin = all(&["PVIN"]);
    let mut ctl = None;
    if vin.is_empty() {
        vin = all(&["VIN", "VINP"]);
    } else {
        ctl = one(&["VIN", "AVIN"]);
    }
    let r = Roles {
        n: up.len(),
        vin,
        sw: all(&["SW", "PH", "VSW", "OUTPUT", "OUT"]),
        gnd: all(&["GND", "AGND", "PGND", "DRGND", "RTN", "PWPD", "PWRPD", "PAD", "EP", "THERMALPAD", "POWERPAD", "SGND"]),
        fb: one(&["FB", "VFB", "VSENSE", "VSNS", "FEEDBACK", "FB_VSET", "SENSE+_FB", "SENSE+", "VOS", "ISENSE", "VADJ"])?,
        out: if module { let v = all(&["VOUT"]); if v.is_empty() { all(&["VO"]) } else { v } } else { vec![] },
        en: one(&["EN", "ENABLE", "SHDN", "EN_SYNC", "ON_OFF_N", "UVLO", "EN_UVLO", "INH_UVLO"]),
        en_low: false,
        bst: one(&["BST", "BOOST", "BOOT", "VBST", "CB", "CBOOT"]),
        pg: one(&["PG", "PGOOD", "PWRGD", "RESET_N"]),
        ctl,
        adj: one(&["IADJ"]),
        sense: one(&["SENSE_P", "SENSE", "VS+"]).filter(|_| module && up.iter().any(|n| n == "VADJ")),
        vcon: one(&["VCON"]),
        vref_out: one(&["VREF"]).filter(|_| up.iter().any(|n| n == "VCON")),
        off: one(&["OTHER_EN"]),
    };
    (!r.vin.is_empty() && !r.gnd.is_empty() && if module { !r.out.is_empty() } else { !r.sw.is_empty() }).then_some(r)
}

/// What the bench measures.
#[derive(Clone, Debug)]
struct Want {
    /// feedback voltage in regulation: the reference, or the output of a fixed part
    vref: f64,
    fixed: bool,
    ilim: Option<f64>,
    iq: Option<f64>,
    ven: Option<f64>,
    /// the datasheet gives only this high level: the part is on (active low: off) from here
    ven_high: Option<f64>,
    ss: Option<f64>,
    fsw: Option<f64>,
    /// on-resistance of the switch and of the low side, both phases together
    ron: (Option<f64>, Option<f64>),
    /// current the inductor may carry backwards
    neg: Option<f64>,
    /// current out of the enable pin
    i_en: Option<f64>,
    /// step-down with the diode outside
    diode: bool,
    adj: Option<Adjust>,
    /// a module's own resistor from the output sense pin to the feedback
    r_int: Option<f64>,
    /// output over control voltage, and the reference output
    gain: Option<(f64, f64)>,
}

impl Want {
    /// Output of the bench circuit: twice the reference, 1.8 V at least; a fixed part has its own.
    fn vout(&self) -> f64 {
        if self.fixed { self.vref } else { (2.0 * self.vref).max(1.8) }
    }
    /// Input of the step-down bench.
    fn vin(&self) -> f64 {
        (2.4 * self.vout()).max(5.0)
    }
}

struct Rig<'a> {
    equiv: &'a Value,
    r: &'a Roles,
}

impl Rig<'_> {
    fn circuit(&self, els: &[El]) -> Option<bs_engine::Circuit> {
        let mut nets: Vec<String> = (0..self.r.n).map(|k| format!("x{k}")).collect();
        for (ks, n) in [(&self.r.vin, "in"), (&self.r.sw, "sw"), (&self.r.out, "out"), (&self.r.gnd, "0")] {
            for &k in ks {
                nets[k] = n.into();
            }
        }
        nets[self.r.fb] = "fb".into();
        if let Some(k) = self.r.en {
            nets[k] = "en".into();
        }
        if let Some(k) = self.r.adj {
            nets[k] = "adj".into();
        }
        if let Some(k) = self.r.sense {
            nets[k] = "out".into();
        }
        for (k, n) in [(self.r.vcon, "vcon"), (self.r.vref_out, "vr"), (self.r.off, "0")] {
            if let Some(k) = k {
                nets[k] = n.into();
            }
        }
        bench_circuit(self.equiv, &nets, els)
    }
    fn op(&self, els: &[El]) -> Option<Point> {
        bs_engine::analysis::op(&self.circuit(els)?).ok().map(Point)
    }
    fn tran(&self, els: &[El], stop: f64, step: f64) -> Option<Waves> {
        bs_engine::analysis::tran(&self.circuit(els)?, stop, step).ok()
    }
}

fn dc(id: &'static str, v: f64, net: &'static str) -> El {
    (id, "vdc", json!({ "v": v }), vec![net, "0"])
}

/// Divider from `out` to `fb`, 10 kohm at the bottom; straight through for a fixed output.
fn divider(ratio: f64) -> Vec<El> {
    vec![
        ("RT", "res", json!({ "r": (1e4 * (ratio - 1.0)).max(1e-3) }), vec!["out", "fb"]),
        ("RB", "res", json!({ "r": if ratio > 1.0 { 1e4 } else { 1e9 } }), vec!["fb", "0"]),
    ]
}

fn wave<'a>(w: &'a Waves, name: &str) -> Option<&'a Vec<f64>> {
    w.series.iter().find(|s| s.name.eq_ignore_ascii_case(name)).map(|s| &s.values)
}

fn mean_after(w: &Waves, name: &str, t0: f64) -> Option<f64> {
    let v = wave(w, name)?;
    let (mut a, mut t) = (0.0, 0.0);
    for k in 1..w.t.len() {
        if w.t[k - 1] >= t0 {
            let d = w.t[k] - w.t[k - 1];
            a += 0.5 * (v[k] + v[k - 1]) * d;
            t += d;
        }
    }
    (t > 0.0).then_some(a / t)
}

type Checks = Vec<(&'static str, f64, f64)>;

/// A bench the engine cannot solve counts as ten limits, so the record shows as out of limit.
fn put(c: &mut Checks, name: &'static str, got: Option<f64>, lim: f64) {
    c.push((name, got.map_or(10.0 * lim, f64::abs), lim));
}

fn bench_buck(equiv: &Value, r: &Roles, w: &Want) -> Checks {
    let rig = Rig { equiv, r };
    let vo = w.vout();
    let vin = w.vin();
    let on_v = if r.en_low { 0.0 } else { vin };
    // the capacitor takes no more than a tenth of an ampere through the soft start
    let cap = 2.2e-5 * w.ss.map_or(1.0, |t| (t / 1e-3).min(1.0));
    let stage = |ven: f64| -> Vec<El> {
        let mut e = vec![dc("VIN", vin, "in"), dc("VEN", ven, "en"), ("C1", "cap", json!({ "c": cap }), vec!["out", "0"])];
        if r.out.is_empty() {
            e.push(("L1", "ind", json!({ "l": 1e-5 }), vec!["sw", "out"]));
        }
        match w.r_int {
            // only the resistor to ground is outside
            Some(x) => e.push(("RB", "res", json!({ "r": x / (vo / w.vref - 1.0) }), vec!["fb", "0"])),
            None => e.extend(divider(vo / w.vref)),
        }
        if w.diode {
            e.push(("D1", "diode", json!({}), vec!["0", "sw"]));
        }
        if let Some(a) = w.adj {
            e.push(dc("VADJ", a.clamp, "adj"));
        }
        if let Some((g, _)) = w.gain {
            e.push(dc("VCON", w.vref / g, "vcon"));
        }
        e
    };
    let with = |ven: f64, x: El| {
        let mut e = stage(ven);
        e.push(x);
        e
    };
    let load = |i: f64| -> El { ("IL", "idc", json!({ "i": i }), vec!["0", "out"]) };
    let small = 0.1 * w.ilim.unwrap_or(3.0);
    let mut c = Checks::new();
    put(&mut c, if w.fixed { "output voltage" } else { "reference" }, rig.op(&with(on_v, load(small))).and_then(|p| p.v("fb")).map(|v| rel(v, w.vref)), LIM_REF);
    if let Some(a) = w.adj {
        let at = |v: f64| {
            let mut e = with(on_v, load(small));
            e.retain(|x| x.0 != "VADJ");
            e.push(dc("VADJ", v, "adj"));
            rig.op(&e)
        };
        put(&mut c, "set point", at(a.row.0).and_then(|p| p.v("fb")).map(|v| rel(v, a.row.1)), LIM_REF);
        put(&mut c, "adjust pin current", at(a.pts[1].0).and_then(|p| p.i("VADJ")).map(|i| rel(i, a.pts[1].1)), LIM_IQ);
    }
    if w.r_int.is_some() {
        put(&mut c, "output through the inner resistor", rig.op(&with(on_v, load(small))).and_then(|p| p.v("out")).map(|v| rel(v, vo)), LIM_REF);
    }
    if let Some((g, vr)) = w.gain {
        // half the control voltage, half the output
        let mut e = with(on_v, load(small));
        e.retain(|x| x.0 != "VCON");
        e.push(dc("VCON", 0.5 * w.vref / g, "vcon"));
        put(&mut c, "output at half the control voltage", rig.op(&e).and_then(|p| p.v("fb")).map(|v| rel(v, 0.5 * w.vref)), LIM_REF);
        if r.vref_out.is_some() {
            put(&mut c, "reference output", rig.op(&with(on_v, load(small))).and_then(|p| p.v("vr")).map(|v| rel(v, vr)), LIM_REF);
        }
    }
    if let Some(il) = w.ilim {
        // the output held at 90 % by a source
        let i = rig.op(&with(on_v, dc("VO", 0.9 * vo, "out"))).and_then(|p| p.i("VO"));
        put(&mut c, "current limit", i.map(|i| rel(-i, il)), LIM_ILIM);
    }
    if let Some(ing) = w.neg {
        // the output held 10 % above its value: the current runs back
        let i = rig.op(&with(on_v, dc("VO", 1.1 * vo, "out"))).and_then(|p| p.i("VO"));
        put(&mut c, "negative current limit", i.map(|i| rel(i, ing)), LIM_ILIM);
    }
    if w.ron.0.is_some() || w.ron.1.is_some() {
        // the averaged form shows its resistances as input power. The loss of a load at a long and at a short duty: each is
        // the two resistances in the ratio of the duty
        let i = 0.3 * w.ilim.unwrap_or(3.0);
        let loss = |d: f64| {
            let set = |x: Option<f64>| {
                let mut e = stage(0.0);
                e.retain(|q| q.0 != "VIN" && q.0 != "VEN");
                e.push(dc("VIN", vo / d, "in"));
                e.push(dc("VEN", if r.en_low { 0.0 } else { 3.0 * w.ven.unwrap_or(1.2) }, "en"));
                e.extend(x.map(load));
                rig.op(&e)
            };
            let (full, none) = (set(Some(i))?, set(None)?);
            let out = if r.out.is_empty() { full.v("sw")? } else { full.v("out")? };
            Some((((full.i("VIN")? - none.i("VIN")?) * vo / d - out * i) / (i * i), out * d / vo))
        };
        let got = loss(0.8).zip(loss(0.2)).map(|((a, da), (b, db))| {
            let slope = (a - b) / (da - db);
            (a + (1.0 - da) * slope, a - da * slope)
        });
        if let Some(x) = w.ron.0 {
            put(&mut c, "switch resistance", got.map(|g| rel(g.0, x)), LIM_RON);
        }
        if let Some(x) = w.ron.1 {
            put(&mut c, "low side resistance", got.map(|g| rel(g.1, x)), LIM_RON);
        }
    }
    if let Some(q) = w.iq {
        // no load but the divider, whose share of the input current is taken out
        let share = if w.fixed { 0.0 } else { w.r_int.map_or(w.vref / 1e4, |x| (vo - w.vref) / x) * vo / vin };
        put(&mut c, "supply current", rig.op(&stage(on_v)).and_then(|p| p.i("VIN")).map(|i| rel(i - share, q)), LIM_IQ);
    }
    if let (Some(v), true) = (w.ven, r.en.is_some()) {
        // on 5 % above the threshold, off 5 % below it
        let at = |v: f64| rig.op(&with(v, load(1e-3 * small))).and_then(|p| p.v("fb")).map(|x| x > 0.5 * w.vref);
        let on = |k: f64| at(k * v);
        let (a, b, off) = if r.en_low { (0.95, 1.05, 3.0) } else { (1.05, 0.95, 0.0) };
        let ok = match w.ven_high {
            Some(v) => at(v) == Some(!r.en_low) && at(0.0) == Some(r.en_low),
            None => on(a) == Some(true) && on(b) == Some(false) && on(off) == Some(false),
        };
        put(&mut c, "enable threshold", Some(if ok { 0.05 } else { 1.0 }), LIM_VEN);
    }
    if let (Some(ss), Some(v), true) = (w.ss, w.ven.or(Some(1.2)), r.en.is_some()) {
        // the enable steps at 10 % of the ramp; the ramp from its 10 % to its 90 % value
        // a resistor for the load: a current source pulls the output of the disabled part below ground
        let mut e = with(0.0, ("RL", "res", json!({ "r": vo / (1e-3 * small) }), vec!["out", "0"]));
        e.retain(|x| x.0 != "VEN");
        e.push(("VEN", "vpulse", json!({ "v1": 0, "v2": 2.0 * v, "delay": 0.1 * ss, "rise": 1e-6, "width": 10.0 * ss, "period": 20.0 * ss }), vec!["en", "0"]));
        let t = rig.tran(&e, 2.5 * ss, ss / 200.0).and_then(|w2| {
            let f = wave(&w2, "V(fb)")?;
            let at = |k: f64| f.iter().position(|x| *x >= k * w.vref).map(|j| w2.t[j]);
            Some((at(0.9)? - at(0.1)?) / 0.8)
        });
        put(&mut c, "soft start", t.map(|t| rel(t, ss)), LIM_SS);
    }
    c
}

fn bench_boost(equiv: &Value, r: &Roles, w: &Want) -> Checks {
    let rig = Rig { equiv, r };
    let (vin, vo) = (5.0, 12.0f64.max(2.0 * w.vref));
    let fsw = w.fsw.unwrap_or(1.2e6);
    // ripple current 30 % of the limit at a duty near 0.6
    let il = w.ilim.unwrap_or(4.0);
    let l = vin * 0.6 / fsw / (0.3 * il);
    let stage = |ven: f64| -> Vec<El> {
        vec![
            dc("VIN", vin, "in"),
            dc("VP", vin, "pwr"),
            dc("VEN", ven, "en"),
            ("L1", "ind", json!({ "l": l }), vec!["pwr", "sw"]),
            ("D1", "diode", json!({}), vec!["sw", "out"]),
        ]
    };
    let mut c = Checks::new();
    let step = 0.05 / fsw;
    // regulation and frequency: continuous current at 40 % of the limit (at the edge of it the switch node rings through its
    // threshold). The capacitor goes with the limit, so every part starts in the same time.
    let mut e = stage(3.0 * w.ven.unwrap_or(1.2));
    e.extend(divider(vo / w.vref));
    e.push(("C1", "cap", json!({ "c": 1.2e-5 * il }), vec!["out", "0"]));
    e.push(("RL", "res", json!({ "r": vo * vo / (0.4 * il * vin) }), vec!["out", "0"]));
    let run = rig.tran(&e, 4e-3, 4.0 * step);
    put(&mut c, "reference", run.as_ref().and_then(|w2| mean_after(w2, "V(fb)", 3e-3)).map(|v| rel(v, w.vref)), LIM_REF);
    if let Some(f) = w.fsw {
        let got = run.as_ref().and_then(|w2| {
            let v = wave(w2, "V(sw)")?;
            let up: Vec<f64> = (1..v.len()).filter(|&k| w2.t[k] > 3e-3 && v[k - 1] < 0.5 * vin && v[k] >= 0.5 * vin).map(|k| w2.t[k]).collect();
            let n = up.len();
            (n > 10).then(|| (n - 1) as f64 / (up[n - 1] - up[0]))
        });
        put(&mut c, "switching frequency", got.map(|g| rel(g, f)), LIM_FSW);
    }
    if let Some(il) = w.ilim {
        // the output held below its value: the command climbs to the limit (the loop's integrator: 0.1 ms per volt at FB) and
        // the switch opens there
        let mut e = stage(3.0 * w.ven.unwrap_or(1.2));
        e.extend(divider(vo / w.vref));
        e.push(dc("VO", 0.9 * vo, "out"));
        let run = rig.tran(&e, 2e-4 / (0.1 * w.vref), step);
        let pk = run.as_ref().and_then(|w2| wave(w2, "I(L1)").map(|i| i.iter().fold(0.0f64, |m, x| m.max(x.abs()))));
        put(&mut c, "current limit", pk.map(|p| rel(p, il)), LIM_ILIM);
        if let Some(x) = w.ron.0 {
            // the closed switch at a good part of the peak current: the middle one of its readings
            let got = run.as_ref().zip(pk).and_then(|(w2, pk)| {
                let (v, i) = (wave(w2, "V(sw)")?, wave(w2, "I(L1)")?);
                let mut q: Vec<f64> = v.iter().zip(i).filter(|(v, i)| **v < 0.3 * vin && i.abs() > 0.6 * pk).map(|(v, i)| v / i.abs()).collect();
                q.sort_by(f64::total_cmp);
                q.get(q.len() / 2).copied()
            });
            put(&mut c, "switch resistance", got.map(|g| rel(g, x)), LIM_RON);
        }
    }
    if let Some(x) = w.i_en {
        let mut e = stage(0.0);
        e.push(dc("VF", 1.2 * w.vref, "fb"));
        e.push(("RL", "res", json!({ "r": 1e4 }), vec!["out", "0"]));
        put(&mut c, "enable pull-up", rig.op(&e).and_then(|p| p.i("VEN")).map(|i| rel(-i, x)), LIM_IQ);
    }
    if let Some(q) = w.iq {
        // feedback above the reference: no switching
        let mut e = stage(3.0 * w.ven.unwrap_or(1.2));
        e.push(dc("VF", 1.2 * w.vref, "fb"));
        e.push(("RL", "res", json!({ "r": 1e4 }), vec!["out", "0"]));
        put(&mut c, "supply current", rig.op(&e).and_then(|p| p.i("VIN")).map(|i| rel(i, q)), LIM_IQ);
    }
    if let (Some(v), true) = (w.ven, r.en.is_some()) {
        let at = |v: f64| {
            let mut e = stage(v);
            e.push(dc("VF", 0.5 * w.vref, "fb"));
            e.push(("RL", "res", json!({ "r": 1e4 }), vec!["out", "0"]));
            rig.tran(&e, 20.0 / fsw, step).and_then(|w2| wave(&w2, "V(sw)").map(|x| x.iter().any(|v| *v < 0.5 * vin)))
        };
        let ok = match w.ven_high {
            Some(v) => at(v) == Some(true) && at(0.0) == Some(false),
            None => at(1.05 * v) == Some(true) && at(0.95 * v) == Some(false),
        };
        put(&mut c, "enable threshold", Some(if ok { 0.05 } else { 1.0 }), LIM_VEN);
    }
    c
}

/// Step-down or step-up regulator from datasheet values (the shapes are in the module text).
///
/// `vref` or `vset`, `fsw`, `ilim` (peak) or `ilim_valley` (the low-side limit: the inductor current stops there),
/// `phases` (figures per phase), `ilim_neg` (forced PWM), `ron_hs`, `ron_ls`, `iq`, `ven` or `ven_min`, `ss_time` or `ss_rise` (10 % to 90 %). A figure the datasheet does not give
/// stays at the block default and is named as assumed. Limits: reference 1 %, current limit 15 %, supply current 25 %,
/// enable 10 %, soft start 20 %, frequency 2 %.
pub(super) fn fit_converter(job: &EquivJob, pins: &[String], f: &PartFacts) -> Option<EquivOut> {
    let up = upins(pins);
    let bench = |equiv: &Value, x: &Built| if f.family == "boost" { bench_boost(equiv, &x.r, &x.w) } else { bench_buck(equiv, &x.r, &x.w) };
    if !["SW1", "SW2", "EN1", "EN2", "DEF_1", "ADJ2"].iter().all(|k| up.iter().any(|n| n == k)) {
        let mut x = build(job, pins, &up, f, None)?;
        let equiv = if x.units.len() == 1 && x.nodes == x.r.n { x.units.remove(0) } else { json!({ "type": "multi", "nodes": x.nodes - x.r.n, "p": {}, "units": x.units }) };
        let checks = bench(&equiv, &x);
        return Some(make(job, "datasheet-converter", equiv, &checks, x.user, x.detail, true));
    }
    // two converters: the pins as each of them sees them, the second one's own nodes after the first one's
    let of = |c: usize| {
        let names: Vec<String> = up.iter().map(|n| match (n.as_str(), c) {
            ("SW1", 1) | ("SW2", 2) => "SW",
            ("EN1", 1) | ("EN2", 2) => "EN",
            ("DEF_1", 1) | ("ADJ2", 2) => "FB",
            ("EN1" | "EN2", _) => "OTHER_EN",
            ("FB1", 1) => "VOS",
            ("VIN" | "GND" | "MODE_DATA", _) => return n.clone(),
            _ => "OTHER",
        }.to_string()).collect();
        build(job, pins, &names, f, Some(c))
    };
    let (a, b) = (of(1)?, of(2)?);
    let (n, shift) = (a.r.n, a.nodes - a.r.n);
    let mut units = a.units.clone();
    for mut u in b.units.clone() {
        for p in u["pins"].as_array_mut()? {
            let k = p.as_u64()? as usize;
            if k >= n {
                *p = json!(k + shift);
            }
        }
        units.push(u);
    }
    let equiv = json!({ "type": "multi", "nodes": shift + b.nodes - n, "p": {}, "units": units });
    let mut checks = bench(&equiv, &a);
    checks.extend(bench(&equiv, &b));
    let mut user = a.user;
    user.figure(f.v("ilim2").map_or("two converters".to_string(), |x| format!("two converters, the second limits at {}", amp(x))));
    Some(make(job, "datasheet-converter", equiv, &checks, user, format!("two converters; first: {}; second: {}", a.detail, b.detail), true))
}

/// One converter: the units, the nodes with the pins, what the bench needs, and the texts.
struct Built {
    units: Vec<Value>,
    nodes: usize,
    r: Roles,
    w: Want,
    user: HowText,
    detail: String,
}

/// The record of one converter; `ch` is its number in a dual part.
fn build(job: &EquivJob, pins: &[String], up: &[String], f: &PartFacts, ch: Option<usize>) -> Option<Built> {
    let (boost, module) = (f.family == "boost", f.family == "buck_module");
    let mut r = roles(up, module)?;
    r.en_low = f.v("en_low").is_some_and(|v| v > 0.5);
    let (vset, vref) = (f.v("vset"), f.v("vref"));
    let v0 = vset.or(vref)?;
    let mut used: Vec<&'static str> = vec![if vset.is_some() { "vset" } else { "vref" }];
    let mut p = Map::new();
    p.insert("vref".into(), json!(v0));
    let sync = module || f.v("ron_ls").is_some() || f.missing.iter().any(|m| m == "ron_ls");
    let mut user_figs: Vec<String> = vec![if vset.is_some() { format!("output {} V", n3(v0)) } else { format!("reference {} V", n3(v0)) }];
    let mut figs = user_figs.clone();
    let mut w = Want { vref: v0, fixed: vset.is_some(), ilim: None, iq: f.v("iq"), ven: None, ven_high: None, ss: f.v("ss_time").or(f.v("ss_rise").map(|t| t / 0.8)), fsw: f.v("fsw"), ron: (None, None), neg: f.v("ilim_neg"), i_en: f.v("i_en"), diode: !sync, adj: r.adj.and(Adjust::of(f)), r_int: r.sense.and(f.v("r_int")), gain: r.vcon.and(f.v("gain").zip(f.v("vref_gain")).map(|(g, x)| (g, x / g))) };
    if r.vcon.is_some() && w.gain.is_none() {
        return None;
    }
    // two phases with a switch pin each: the block is both together, twice the limit through half the resistance. The
    // record ties their switch pins, so the two inductors share the current
    let ph = f.v("phases").unwrap_or(1.0);
    if ph > 1.0 {
        used.push("phases");
        figs.push(format!("{} phases as one", n3(ph)));
    }
    let valley = f.v("ilim").is_none() && f.v("ilim_valley").is_some();
    if let Some(il) = f.v("ilim2").filter(|_| ch == Some(2)).or_else(|| f.v("ilim")).or_else(|| f.v("ilim_valley")) {
        p.insert("ilim".into(), json!(ph * il));
        w.ilim = Some(ph * il);
        used.push(if valley { "ilim_valley" } else { "ilim" });
        let t = format!("current limit {}{}", amp(il), if ph > 1.0 { " per phase" } else if valley { " in the valley" } else { "" });
        user_figs.push(t.clone());
        figs.push(t);
    }
    if let Some(ing) = f.v("ilim_neg") {
        p.insert("ilim_neg".into(), json!(ing));
        used.push("ilim_neg");
        figs.push(format!("negative current limit {}", amp(ing)));
    }
    for (k, key, what) in [("ron_hs", if boost { "ron" } else { "ron_hs" }, if boost || !sync { "switch" } else if r.vcon.is_some() { "input to output" } else { "high side" }), ("ron_ls", "ron_ls", "low side")] {
        if let Some(x) = f.v(k) {
            p.insert(key.into(), json!(x / ph));
            if k == "ron_hs" {
                w.ron.0 = Some(x / ph);
            } else {
                w.ron.1 = Some(x / ph);
            }
            used.push(k);
            user_figs.push(format!("{what} {}", ohm(x)));
            figs.push(format!("{what} {}", ohm(x)));
        }
    }
    if let Some(x) = f.v("fsw") {
        p.insert("fsw".into(), json!(x));
        used.push("fsw");
        figs.push(format!("switching frequency {} kHz{}", n3(x / 1e3), if boost { "" } else { " (stored; the averaged form does not switch)" }));
        if boost {
            user_figs.push(format!("switching at {} kHz", n3(x / 1e3)));
        }
    }
    if let Some(q) = f.v("iq") {
        used.push("iq");
        user_figs.push(format!("supply current {}", amp(q)));
        figs.push(format!("supply current {}", amp(q)));
        if !boost {
            // the block's switch pin leaks 1 uS to ground, which the input feeds: part of the datasheet current. Without a
            // load 3.3 V leave 1.4 uA at the input
            let leak = if w.fixed { 1e-6 * v0 * v0 / w.vin() } else { 0.0 };
            if ch.is_some() {
                // the block draws its supply current also when it is off: the converter that is on draws it here
                p.insert("iq".into(), json!(0));
            } else {
                p.insert("iq".into(), json!((q - leak).max(0.0)));
            }
        }
    }
    let ven_min = f.v("ven").is_none();
    if let Some(v) = f.v("ven").or_else(|| f.v("ven_min")) {
        let level = if ven_min { INSIDE * v } else { v };
        w.ven = Some(level);
        w.ven_high = ven_min.then_some(v);
        used.push(if ven_min { "ven_min" } else { "ven" });
        if !boost {
            p.insert("ven_on".into(), json!(level));
        }
        let t = match (ven_min, r.en_low) {
            (true, false) => format!("on from {} V at the enable", n3(v)),
            (true, true) => format!("off from {} V at the enable", n3(v)),
            (false, low) => format!("enable threshold {} V{}", n3(v), if low { ", active low" } else { "" }),
        };
        user_figs.push(t.clone());
        figs.push(t);
    }
    if let Some((g, vr)) = w.gain {
        used.extend(["gain", "vref_gain"]);
        user_figs[0] = format!("output {} x VCON", n3(g));
        figs.push(format!("output {} x VCON, VREF {} V", n3(g), n3(vr)));
    }
    if let Some(x) = w.r_int {
        used.push("r_int");
        figs.push(format!("divider resistor inside {}", ohm(x)));
        user_figs.insert(1, format!("divider resistor inside {}", ohm(x)));
    }
    if let Some(ss) = w.ss {
        p.insert("ss_time".into(), json!(ss));
        // some datasheets give the rise from 10 % to 90 %, 0.8 of the whole ramp
        let rise = f.v("ss_rise");
        used.push(if rise.is_some() { "ss_rise" } else { "ss_time" });
        user_figs.push(format!("soft start {}", dur(rise.unwrap_or(ss))));
        figs.push(rise.map_or_else(|| format!("soft start {}", dur(ss)), |t| format!("soft start {} from 10 % to 90 %", dur(t))));
    }

    let mut nodes = r.n;
    let mut node = || {
        nodes += 1;
        nodes - 1
    };
    let (vin, gnd) = (r.vin[0], r.gnd[0]);
    let sw = r.sw.first().copied().unwrap_or_else(&mut node);
    let mut units: Vec<Value> = Vec::new();
    if boost {
        let en = r.en?;
        let e = node();
        let k = w.ven.map_or(1.0, |v| 1.2 / v);
        units.push(json!({ "type": "boostic", "variant": "async", "p": Value::Object(p), "pins": [sw, gnd, r.fb, e, vin] }));
        units.push(json!({ "type": "bsrc", "p": { "out": "v", "expr": format!("{k}*v(2,3)") }, "pins": [e, gnd, en, gnd] }));
        if let Some(q) = w.iq {
            // the block draws 0.5 mA of its own
            let x = q - 0.5e-3;
            if x.abs() > 1e-6 {
                units.push(json!({ "type": "bsrc", "p": { "out": "i", "expr": format!("{x}*limit(v(0,1),0,1)") }, "pins": [vin, gnd] }));
            }
        }
        if let Some(i) = f.v("i_en") {
            // an open EN enables: the pin's own pull-up current
            used.push("i_en");
            figs.push(format!("enable pull-up {}", amp(i)));
            units.push(json!({ "type": "bsrc", "p": { "out": "i", "expr": format!("{i}*limit(5*v(0,1),0,1)") }, "pins": [vin, en] }));
        }
        units.push(json!({ "type": "res", "p": { "r": 1e8 }, "pins": [en, gnd] }));
    } else {
        let variant = if sync { "sync" } else { "async" };
        // a pin the part does not have gets a node of its own: EN is then pulled up to VIN by the block
        let mut map = vec![vin, sw, gnd, r.fb, r.en.unwrap_or_else(&mut node), r.bst.unwrap_or_else(&mut node)];
        if let (Some(e), true) = (r.en, r.en_low) {
            // the enable mirrored at its threshold: on while EN is below it, an open EN is low
            map[4] = node();
            units.push(json!({ "type": "bsrc", "p": { "out": "v", "expr": format!("{}-v(2,3)", 2.0 * w.ven?) }, "pins": [map[4], gnd, e, gnd] }));
            units.push(json!({ "type": "res", "p": { "r": 1e6 }, "pins": [e, gnd] }));
        }
        if module {
            // without a figure 2.2 uH; the averaged output needs it for its transient only
            let l = f.v("l_int").unwrap_or(2.2e-6);
            if f.v("l_int").is_some() {
                used.push("l_int");
                figs.push(format!("inductor {} uH", n3(l * 1e6)));
            }
            units.push(json!({ "type": "ind", "p": { "l": l }, "pins": [sw, r.out[0]] }));
        }
        if let (Some(k), Some(x)) = (r.sense, w.r_int) {
            units.push(json!({ "type": "res", "p": { "r": x }, "pins": [k, r.fb] }));
        }
        if sync {
            map.push(r.pg.unwrap_or_else(&mut node));
        } else if let Some(k) = r.pg {
            // the same open-drain output for a part whose diode stands outside: low below 92 % of the reference
            units.push(json!({ "type": "vswitch", "p": { "von": -0.915 * v0, "voff": -0.925 * v0, "ron": 50, "roff": 1e9 }, "pins": [k, gnd, gnd, r.fb] }));
        }
        if let (Some(k), Some(a)) = (r.adj, w.adj) {
            used.extend(["adj_ratio", "adj_v1", "adj_i1", "adj_v2", "adj_i2", "adj_row", "vref_row"]);
            user_figs.insert(1, format!("set by the {} pin", pins[k].trim()));
            figs.push(format!("reference V({}) / {}, {} V at most", pins[k].trim(), n3(a.ratio), n3(v0)));
            map[3] = node();
            units.push(json!({ "type": "bsrc", "p": { "out": "v", "expr": format!("v(2,1)+{v0}-limit(v(3,1),0,{})/{}", a.clamp, a.ratio) }, "pins": [map[3], gnd, r.fb, k] }));
            let [(v1, i1), (v2, i2)] = a.pts;
            let g = (i2 - i1) / (v2 - v1);
            units.push(json!({ "type": "bsrc", "p": { "out": "i", "expr": format!("{g}*max(v(0,1)-{},0)", v1 - i1 / g) }, "pins": [k, gnd] }));
            units.push(json!({ "type": "res", "p": { "r": 1e9 }, "pins": [r.fb, gnd] }));
        }
        if let (Some(e), Some(_)) = (r.en, ch) {
            // the block pulls its enable up to VIN; the pins of a dual part draw nothing, and an open one is off
            units.push(json!({ "type": "bsrc", "p": { "out": "i", "expr": "-1e-6*v(0,1)" }, "pins": [vin, e] }));
            units.push(json!({ "type": "res", "p": { "r": 1e8 }, "pins": [e, gnd] }));
            // each of the two takes half of what both draw together
            if let (Some(q), Some(ven)) = (f.v("iq_both").map(|x| 0.5 * x).or(w.iq), w.ven) {
                units.push(json!({ "type": "bsrc", "p": { "out": "i", "expr": format!("{q}*limit(100*(v(2,1)-{ven})+0.5,0,1)") }, "pins": [vin, gnd, e] }));
            }
        }
        if let (Some(k), Some((g, vr))) = (r.vcon, w.gain) {
            map[3] = node();
            units.push(json!({ "type": "bsrc", "p": { "out": "v", "expr": format!("v(2,1)+{v0}-{g}*limit(v(3,1),0,{vr})") }, "pins": [map[3], gnd, r.fb, k] }));
            units.push(json!({ "type": "res", "p": { "r": 1e9 }, "pins": [k, gnd] }));
            units.push(json!({ "type": "res", "p": { "r": 1e9 }, "pins": [r.fb, gnd] }));
            if let Some(o) = r.vref_out {
                // the reference stands while the part has its supply
                units.push(json!({ "type": "bsrc", "p": { "out": "v", "expr": format!("limit(v(2,1),0,{vr})") }, "pins": [o, gnd, vin] }));
            }
        }
        units.insert(0, json!({ "type": "buckic", "variant": variant, "p": Value::Object(p), "pins": map }));
    }
    let mut tied: Vec<String> = Vec::new();
    for g in [&r.vin, &r.sw, &r.out, &r.gnd] {
        for &k in g.iter().skip(1) {
            units.push(json!({ "type": "res", "p": { "r": 1e-3 }, "pins": [g[0], k] }));
            tied.push(pins[k].trim().to_string());
        }
    }
    let mut user = HowText::datasheet(&job.mpn, &f.doc, &f.pages(&used));
    for t in user_figs {
        user.figure(t);
    }
    for m in &f.missing {
        match m.as_str() {
            "ilim" => user.assumed(if boost { "current limit 4 A" } else { "current limit 3 A" }),
            "ron_hs" => user.assumed("switch 100 mOhm"),
            "ron_ls" => user.assumed("low side 80 mOhm"),
            "l_int" => user.assumed("inductor 2.2 uH"),
            "iq" => user.assumed("supply current 500 uA"),
            "ven" if r.en.is_some() => user.assumed("enable threshold 1.2 V"),
            "ss_time" => user.assumed("soft start 1 ms"),
            _ => &mut user,
        };
    }
    let mut open: Vec<&'static str> = if boost { vec![] } else { vec!["switching ripple"] };
    for (k, n) in up.iter().enumerate() {
        let what = if Some(k) == r.ctl { Some("control supply") } else { open_function(n) };
        if let Some(what) = what.filter(|x| !open.contains(x)) {
            open.push(what);
        }
    }
    let mut detail = format!(
        "built from datasheet values ({}) for a {} converter ({} block): {}; pins {:?}",
        doc_text(f, &used),
        if boost { "step-up" } else { "step-down" },
        if boost { "boostic async" } else if module { "buckic sync, averaged, and its inductor" } else if sync { "buckic sync, averaged" } else { "buckic async, averaged" },
        figs.join("; "),
        pins
    );
    if !tied.is_empty() {
        detail.push_str(&format!("; {} tied to the first pin of the same node", tied.join(", ")));
    }
    if !f.missing.is_empty() {
        detail.push_str(&format!("; not given in the datasheet's tables, the block's own default applies: {}", f.missing.join(", ")));
    }
    detail.push_str(&format!("; not modelled: {}", open.join(", ")));
    for what in open {
        user.not_modelled(what);
    }
    Some(Built { units, nodes, r, w, user, detail })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn residual(c: &Checks, name: &str) -> f64 {
        c.iter().find(|x| x.0 == name).map(|x| x.1 / x.2).unwrap_or_else(|| panic!("no {name}"))
    }

    #[test]
    fn the_bench_finds_a_wrong_figure() {
        // the block with other values than the wanted ones: each check must see its own
        let r = roles(&["VIN", "SW", "GND", "FB", "EN", "BST"].map(String::from), false).unwrap();
        let w = Want { vref: 0.8, fixed: false, ilim: Some(5.5), iq: Some(146e-6), ven: Some(1.2), ven_high: None, ss: Some(2e-3), fsw: None, ron: (Some(0.05), None), neg: None, i_en: None, diode: true, adj: None, r_int: None, gain: None };
        let rec = |p: Value| json!({ "type": "buckic", "variant": "async", "p": p, "pins": [0, 1, 2, 3, 4, 5] });
        let good = json!({ "vref": 0.8, "ilim": 5.5, "iq": 146e-6, "ven_on": 1.2, "ss_time": 2e-3, "ron_hs": 0.05 });
        let c = bench_buck(&rec(good.clone()), &r, &w);
        assert!(c.len() == 6 && c.iter().all(|x| x.1 / x.2 <= 0.75), "{c:?}");
        for (k, v, name) in [("vref", 0.82, "reference"), ("ilim", 3.0, "current limit"), ("iq", 5e-4, "supply current"), ("ven_on", 1.5, "enable threshold"), ("ss_time", 1e-3, "soft start"), ("ron_hs", 0.07, "switch resistance")] {
            let mut p = good.clone();
            p[k] = json!(v);
            assert!(residual(&bench_buck(&rec(p), &r, &w), name) > 1.0, "{name}");
        }
    }

    #[test]
    fn the_bench_tells_the_two_switches_apart() {
        let r = roles(&["VIN", "SW", "GND", "FB", "EN", "BST", "PG"].map(String::from), false).unwrap();
        let w = Want { vref: 0.8, fixed: false, ilim: Some(4.0), iq: None, ven: Some(1.2), ven_high: None, ss: None, fsw: None, ron: (Some(0.08), Some(0.03)), neg: Some(1.5), i_en: None, diode: false, adj: None, r_int: None, gain: None };
        let rec = |hs: f64, ls: f64, neg: f64| json!({ "type": "buckic", "variant": "sync", "p": { "vref": 0.8, "ilim": 4.0, "ven_on": 1.2, "ron_hs": hs, "ron_ls": ls, "ilim_neg": neg }, "pins": [0, 1, 2, 3, 4, 5, 6] });
        let c = bench_buck(&rec(0.08, 0.03, 1.5), &r, &w);
        assert!(["switch resistance", "low side resistance", "negative current limit"].iter().all(|n| residual(&c, n) < 0.5), "{c:?}");
        // swapped, and without the reverse current
        let c = bench_buck(&rec(0.03, 0.08, 0.0), &r, &w);
        assert!(["switch resistance", "low side resistance", "negative current limit"].iter().all(|n| residual(&c, n) > 1.0), "{c:?}");
    }

    #[test]
    fn the_bench_finds_a_wrong_control_gain_and_a_wrong_inner_divider() {
        let r = roles(&["EN", "VCON", "FB", "SGND", "VOUT", "PGND", "PVIN", "VREF"].map(String::from), true).unwrap();
        let mut w = Want { vref: 3.6, fixed: true, ilim: None, iq: None, ven: Some(1.2), ven_high: None, ss: None, fsw: None, ron: (None, None), neg: None, i_en: None, diode: false, adj: None, r_int: None, gain: Some((2.5, 2.35)) };
        let rec = |g: f64, vr: f64| json!({ "type": "multi", "nodes": 5, "p": {}, "units": [
            { "type": "buckic", "variant": "sync", "p": { "vref": 3.6, "ven_on": 1.2 }, "pins": [6, 8, 3, 9, 0, 10, 11] },
            { "type": "ind", "p": { "l": 2.2e-6 }, "pins": [8, 4] },
            { "type": "bsrc", "p": { "out": "v", "expr": format!("v(2,1)+3.6-{g}*v(3,1)") }, "pins": [9, 3, 2, 1] },
            { "type": "bsrc", "p": { "out": "v", "expr": format!("{vr}") }, "pins": [7, 3] },
            { "type": "res", "p": { "r": 1e-3 }, "pins": [3, 5] },
            { "type": "res", "p": { "r": 1e9 }, "pins": [12, 3] } ] });
        let names = ["output at half the control voltage", "reference output"];
        let c = bench_buck(&rec(2.5, 2.35), &r, &w);
        assert!(names.iter().all(|n| residual(&c, n) <= 1.0), "{c:?}");
        let c = bench_buck(&rec(2.4, 2.3), &r, &w);
        assert!(names.iter().all(|n| residual(&c, n) > 1.0), "{c:?}");
        // the upper resistor inside: 1.43 kohm wanted, 1.5 kohm built
        let r = roles(&["AGND", "VIN", "VADJ", "SENSE_P", "VOUT"].map(String::from), true).unwrap();
        w = Want { vref: 0.6, fixed: false, ven: None, gain: None, r_int: Some(1430.0), ..w };
        let rec = |x: f64| json!({ "type": "multi", "nodes": 4, "p": {}, "units": [
            { "type": "buckic", "variant": "sync", "p": { "vref": 0.6 }, "pins": [1, 5, 0, 2, 6, 7, 8] },
            { "type": "ind", "p": { "l": 2.2e-6 }, "pins": [5, 4] },
            { "type": "res", "p": { "r": x }, "pins": [3, 2] } ] });
        assert!(residual(&bench_buck(&rec(1430.0), &r, &w), "output through the inner resistor") <= 1.0);
        assert!(residual(&bench_buck(&rec(1500.0), &r, &w), "output through the inner resistor") > 1.0);
    }

    #[test]
    fn every_converter_read_from_a_pdf_meets_its_datasheet_in_the_engine() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/model-index/encrypted_figures.json");
        let j: Value = serde_json::from_str(&std::fs::read_to_string(path).expect("figures file")).expect("json");
        let (mut n, mut bad) = (0, Vec::new());
        for g in j["groups"].as_array().unwrap().iter().filter(|g| g["family"] == "boost" || g["family"].as_str().unwrap().starts_with("buck")) {
            for (id, p) in g["parts"].as_object().unwrap() {
                let (mpn, names) = (p["mpn"].as_str().unwrap(), p["pins"].as_str().unwrap());
                let job = EquivJob { id: id.clone(), mpn: mpn.into(), kind: "regulator".into(), path: std::path::PathBuf::from("x.lib"), line: 1, native_only: false, mode: "encrypted".into() };
                let pins: Vec<String> = names.split(' ').map(String::from).collect();
                let o = fit_converter(&job, &pins, facts().get(id).unwrap_or_else(|| panic!("{mpn}: no facts"))).unwrap_or_else(|| panic!("{mpn}: no record"));
                n += 1;
                assert!(super::super::nodes_match(o.equiv.as_ref().unwrap(), pins.len()), "{mpn}: {}", o.equiv.as_ref().unwrap());
                super::super::note_checked(id, &o, &mut bad);
                assert!(o.how.chars().count() <= 240 && !o.how.contains('('), "{}", o.how);
            }
        }
        assert!(n >= 135, "{n} parts");
        assert!(bad.is_empty(), "{} of {n} out of limit:\n{}", bad.len(), bad.join("\n"));
    }

    #[test]
    fn the_shapes_of_real_parts() {
        let up = |s: &str| s.split(' ').map(|x| x.to_uppercase()).collect::<Vec<_>>();
        // power input and control supply apart: the block sits on PVIN and VIN is not tied to it
        let r = roles(&up("BOOT COMP EN GND HICCUP ILIM PH PVIN SYNC_OUT PWRGD RT_CLK SS VSENSE VIN RTN"), false).unwrap();
        assert_eq!((r.vin.as_slice(), r.ctl, r.fb, r.sw.as_slice()), (&[7][..], Some(13), 12, &[6][..]));
        // numbered pins of one node
        let r = roles(&up("BST VIN0 PGND0 PGND1 PGND2 SW0 SW1 PGND3 PGND4 PGND5 VIN1 GND VFB SS EN PG VREG5 MODE"), false).unwrap();
        assert_eq!((r.vin.len(), r.sw.len(), r.gnd.len()), (2, 2, 7));
        assert!(roles(&up("VIN GND FB"), false).is_none());
        // a module has its output behind the inductor, with or without an SW pin
        let r = roles(&up("EN FB GND_0 GND_1 PG VIN_0 VIN_1 VOUT_0 VOUT_1 VOUT_2"), true).unwrap();
        assert_eq!((r.sw.len(), r.out.as_slice()), (0, &[7, 8, 9][..]));
    }
}
