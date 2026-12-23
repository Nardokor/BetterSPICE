//! The level 1 MOSFET with the VDMOS gate-drain curve (`cgdmin`, `cgdmax`, `a`) and `rg`.
//!
//! The gate charges through a resistor with the channel off (threshold 100 V) and the drain held: Q(Vgs, Vgd) = cgs Vgs +
//! the integral of the curve, dQ/dt = (V - Vg) / R. The reference integrates the curve with Simpson's rule and that
//! equation with RK4, so it shares no formula with the engine's closed charge. An engine without the curve has no charge.
use crate::common;
use bs_engine::analysis::{op, tran};
use bs_engine::export::to_spice_deck;
use common::*;

const CMIN: f64 = 2e-11;
const CMAX: f64 = 1e-9;
const A: f64 = 0.7;
const CGS: f64 = 5e-10;
const R: f64 = 1000.0;

/// The curve of ngspice's DevCapVDMOS (n-type sign).
fn cgd(v: f64) -> f64 {
    let s = (CMAX - CMIN) / (1.0 + std::f64::consts::FRAC_PI_2);
    s * if v > 0.0 { (A * v).tanh() } else { (A * v).atan() } + CMAX - s
}

/// Gate node voltage at each time of `ts` behind `R` ohms on a step to `vg`, the drain at `vd`.
fn exact(vg: f64, vd: f64, ts: &[f64]) -> Vec<f64> {
    let f = |v: f64| (vg - v) / (R * (CGS + cgd(v - vd)));
    let (mut t, mut v, h, mut out) = (0.0, 0.0, 1e-10, vec![]);
    for &want in ts {
        while t < want - h / 2.0 {
            let k1 = f(v);
            let k2 = f(v + h / 2.0 * k1);
            let k3 = f(v + h / 2.0 * k2);
            let k4 = f(v + h * k3);
            v += h / 6.0 * (k1 + 2.0 * k2 + 2.0 * k3 + k4);
            t += h;
        }
        out.push(v);
    }
    out
}

/// The part with `extra` keys, its gate behind `rext`, `sgn` -1 for the p-channel mirror.
fn circuit(sgn: f64, rext: f64, extra: &str) -> bs_engine::circuit::Circuit {
    let (kind, vto) = if sgn > 0.0 { ("nmos", 100.0) } else { ("pmos", -100.0) };
    net(&[
        ("VG", "vpulse", &["in", "0"], &format!(r#"{{"v1":0,"v2":{},"delay":0,"rise":1e-12,"fall":1e-12,"width":1e-5,"period":1}}"#, 10.0 * sgn)),
        ("RG", "res", &["in", "g"], &format!(r#"{{"r":{rext}}}"#)),
        ("VD", "vdc", &["d", "0"], &format!(r#"{{"v":{}}}"#, 6.0 * sgn)),
        ("M1", kind, &["d", "g", "0"], &format!(r#"{{"vto":{vto},"kp":1,"cgs":{CGS},"cgdmin":{CMIN},"cgdmax":{CMAX},"a":{A}{extra}}}"#)),
    ])
}

const TS: [f64; 5] = [2e-7, 5e-7, 1e-6, 1.5e-6, 3e-6];

#[test]
fn the_gate_charges_along_the_curve() {
    let want = exact(10.0, 6.0, &TS);
    for sgn in [1.0, -1.0] {
        let w = tran(&circuit(sgn, R, ""), 4e-6, 2e-9).unwrap();
        for (t, v) in TS.iter().zip(&want) {
            let got = sgn * wave_at(&w, "V(g)", *t);
            println!("sign {sgn} t {t:e}: {got:.6} V, reference {v:.6} V");
            assert!((got - v).abs() < 1e-3, "sign {sgn} t {t:e}: {got} V, reference {v} V");
        }
    }
}

/// `rg` is in series with the gate: half the resistance inside gives the same charge current.
#[test]
fn the_gate_resistance_is_in_series_with_the_capacitances() {
    let want = exact(10.0, 6.0, &TS);
    let w = tran(&circuit(1.0, R / 2.0, r#","rg":500"#), 4e-6, 2e-9).unwrap();
    for (t, v) in TS.iter().zip(&want) {
        let got = wave_at(&w, "V(g)", *t);
        let pin = 0.5 * (10.0 + v);
        assert!((got - pin).abs() < 1e-3, "t {t:e}: {got} V at the gate pin, reference {pin} V");
    }
}

/// A gate cycle gives back the charge it took: the drain rail of a stage that switches gains nothing over many cycles.
#[test]
fn a_gate_cycle_returns_its_charge() {
    let c = net(&[
        ("VG", "vsin", &["g", "0"], r#"{"amp":10,"freq":1e6,"offset":0}"#),
        ("M1", "nmos", &["d", "g", "0"], &format!(r#"{{"vto":100,"kp":1,"is":1e-30,"cgdmin":{CMIN},"cgdmax":{CMAX},"a":{A}}}"#)),
        // large enough that the drain never opens the body diode
        ("CD", "cap", &["d", "0"], r#"{"c":1e-7,"ic":0}"#),
        ("RD", "res", &["d", "0"], r#"{"r":1e12}"#),
    ]);
    let w = tran(&c, 5.1e-5, 5e-9).unwrap();
    // at the zero crossings the drain is back where the cycle began
    let first = wave_at(&w, "V(d)", 1e-6);
    let last = wave_at(&w, "V(d)", 5e-5);
    println!("V(D) after 1 cycle {first:e} V, after 50 {last:e} V");
    assert!((last - first).abs() < 1e-4, "the drain drifted from {first} V to {last} V");
}

/// The curve and `rg` leave the DC solution alone, and the deck carries both.
#[test]
fn dc_is_unchanged_and_the_deck_has_the_curve() {
    let stage = |extra: &str| {
        net(&[
            ("VD", "vdc", &["r", "0"], r#"{"v":12}"#),
            ("RD", "res", &["r", "d"], r#"{"r":10}"#),
            ("VG", "vdc", &["g", "0"], r#"{"v":3.5}"#),
            ("M1", "nmos:power", &["d", "g", "0"], &format!(r#"{{"vto":3,"kp":5,"lambda":0.01,"bodyDiode":1{extra}}}"#)),
        ])
    };
    let with = stage(r#","cgs":1e-9,"cgdmin":2e-11,"cgdmax":1e-9,"a":0.7,"rg":2"#);
    let (a, b) = (v(&op(&stage("")).unwrap(), "d"), v(&op(&with).unwrap(), "d"));
    assert_eq!(a.to_bits(), b.to_bits(), "{a} V without, {b} V with");
    let deck = to_spice_deck(&with, &[".op"]);
    assert!(deck.contains("_RG") && deck.contains(" Q='"), "{deck}");
    assert!(!to_spice_deck(&stage(""), &[".op"]).contains(" Q='"));
}
