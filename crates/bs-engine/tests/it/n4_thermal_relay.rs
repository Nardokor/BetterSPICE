//! N4 (1.3.0): a transient that starts like ngspice `.tran ... uic` (an `ic` on a capacitor or inductor, or the live
//! view's `sim.start: "rest"`) has every node at 0 V and no operating point (`Engine::uic_start`). Stateful thermal,
//! self-heating, relay and SSR parts must be at their physical rest state there: a state inferred from the all-zero
//! point (as the battery's polarisation voltage was, `ext/board.rs`, commit `6e00abdbf`) would be a bug.
//!
//! No part in this family takes a settled state from the all-zero point (the battery was the only case of that class
//! in the ext devices). These are the passing checks that keep it so, for every stateful part in
//! `devices/ext/thermal.rs`, `devices/ext/relay.rs`, `devices/ext/ssr.rs` and `devices/selfheat.rs`:
//! (a) the state readout right after `uic_start`,
//! (b) a uic start against a solved rest operating point followed by the same source step (the two must agree; a
//!     state inferred from the all-zero point would not), and
//! (c) a hand calculation, or ngspice where the part has an export.
//!
//! ngspice note: the fuse and PPTC export as fixed cold resistors, so a melt/trip has no ngspice reference; the relay,
//! SSR and the R(T) parts are approximate-class and not exported. A self-heated VDMOS is exported with ngspice's
//! thermal network: from an operating point the two agree (`selfheat_vdmos_uic_and_ngspice`), but ngspice's
//! `.tran ... uic` starts the thermal node at 0 degC, so it is not a rest-start reference for self-heating (the engine
//! starts at the ambient, which is the documented intent).
use crate::common;
use bs_engine::analysis;
use bs_engine::engine::Engine;
use bs_engine::*;
use common::*;

fn state_at_uic(c: &Circuit) -> Vec<(String, Vec<(String, f64)>)> {
    let mut e = Engine::new(c).unwrap_or_else(|d| panic!("{d:#?}"));
    e.uic_start();
    let mut out = Vec::new();
    for k in 0..c.parts.len() {
        let mut buf = Vec::new();
        e.readouts_of(k, &mut buf);
        out.push((c.parts[k].id.clone(), buf.into_iter().map(|(n, v)| (n.to_string(), v)).collect()));
    }
    out
}

fn readout_at_uic(c: &Circuit, id: &str) -> Vec<(String, f64)> {
    state_at_uic(c).into_iter().find(|(i, _)| i == id).unwrap_or_else(|| panic!("no part {id}")).1
}

fn ro_at_uic(c: &Circuit, id: &str, key: &str) -> f64 {
    readout_at_uic(c, id).into_iter().find(|(n, _)| n == key).unwrap_or_else(|| panic!("no readout {key} of {id}")).1
}

/// A source that is on at t = 0 in the uic circuit (`vdc`), or a `vpulse` from 0 to the same value at t = 0 for the
/// solved rest operating point (so the operating point is the rest state and the transient starts from it).
fn src(v: f64, uic: bool) -> String {
    if uic {
        format!(r#"{{"v":{v}}}"#)
    } else {
        format!(r#"{{"v1":0,"v2":{v},"delay":0,"rise":1e-9,"width":1e9,"period":2e9}}"#)
    }
}

fn cap(uic: bool) -> &'static str {
    if uic {
        r#"{"c":1e-7,"ic":0}"#
    } else {
        r#"{"c":1e-7}"#
    }
}

type S = (&'static str, &'static str, &'static [&'static str], String);
type VS = (&'static str, &'static str);

fn build(parts: &[S], vars: &[VS]) -> Circuit {
    let p: Vec<(&str, &str, &[&str], &str)> = parts.iter().map(|(id, ty, pins, p)| (*id, *ty, *pins, p.as_str())).collect();
    net_var(&p, vars)
}

/// Worst |A - B| over `ts` for each signal. A is the uic start (source on at t = 0, capacitor ic = 0), B the same
/// circuit solved at its rest operating point and then stepped by the same source at t = 0. A state taken from the
/// all-zero point (the N3 battery bug) makes them disagree.
fn uic_vs_rest(label: &str, a: &Waves, b: &Waves, names: &[&str], ts: &[f64]) -> f64 {
    let mut all = 0.0f64;
    for n in names {
        let mut worst = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
        for &t in ts {
            let (va, vb) = (wave_at(a, n, t), wave_at(b, n, t));
            let d = (va - vb).abs();
            if d > worst.0 {
                worst = (d, t, va, vb);
            }
        }
        all = all.max(worst.0);
        println!("  {label} {n}: worst |A-B| = {:.3e} at t = {:.6} (A {:.9}, B {:.9})", worst.0, worst.1, worst.2, worst.3);
    }
    all
}

fn falling_crossings(w: &Waves, name: &str, level: f64) -> Vec<f64> {
    let s = wave(w, name);
    let mut out = Vec::new();
    for k in 1..s.len() {
        if s[k - 1] > level && s[k] <= level {
            let f = (level - s[k - 1]) / (s[k] - s[k - 1]);
            out.push(w.t[k - 1] + f * (w.t[k] - w.t[k - 1]));
        }
    }
    out
}

/// ngspice sample at time t (linear interpolation, like `wave_at`).
fn ng_at(w: &bs_ngspice::NgWaves, name: &str, t: f64) -> f64 {
    let s = w.get(name).unwrap_or_else(|| panic!("ngspice has no {name}: {:?}", w.series.iter().map(|s| &s.name).collect::<Vec<_>>()));
    let k = w.x.partition_point(|&x| x < t);
    if k == 0 {
        s.values[0]
    } else if k >= w.x.len() {
        s.values[s.values.len() - 1]
    } else {
        let (t0, t1) = (w.x[k - 1], w.x[k]);
        s.values[k - 1] + (s.values[k] - s.values[k - 1]) * (t - t0) / (t1 - t0)
    }
}

// ----------------------------------------------------------------------------------------------- relay

fn relay_circuit(uic: bool) -> Circuit {
    build(
        &[
            ("VC", if uic { "vdc" } else { "vpulse" }, &["COIL", "0"], src(5.0, uic)),
            ("C1", "cap", &["COIL", "0"], cap(uic).to_string()),
            ("VS", "vdc", &["VS", "0"], r#"{"v":5}"#.into()),
            ("K1", "relay", &["COIL", "0", "VS", "NO", "NC"], "{}".into()),
            ("RNO", "res", &["NO", "0"], r#"{"r":1000}"#.into()),
            ("RNC", "res", &["NC", "0"], r#"{"r":1000}"#.into()),
        ],
        &[("K1", "spdt")],
    )
}

/// SPDT relay, 5 V coil driven at t = 0 with an ic = 0 capacitor across it: the coil current and the contacts start
/// at rest (released, NC closed). DEVICES_EXT A1 and the datasheet operate time: NO closes t_op after the rated
/// voltage step, which is pick at tau ln 4 (tau = L / R) plus the armature travel t_op - tau ln 4; NC opens 0.4 of
/// the travel after pick. In ngspice terms this is a `.tran ... uic` start with the coil current at 0.
#[test]
fn relay_starts_released_from_uic_and_operates_at_t_op() {
    let (r, l, vpick): (f64, f64, f64) = (70.0, 0.05, 3.75);
    let t_rise = l / r * (5.0 / (5.0 - vpick)).ln();
    let t_up = 5e-3 - t_rise;
    let t_pick = t_rise;
    let t_nc = t_pick + 0.4 * t_up;
    let a = relay_circuit(true);
    let uic = readout_at_uic(&a, "K1");
    assert_eq!(uic, vec![("state".to_string(), 0.0), ("a".to_string(), 0.0), ("i_coil".to_string(), 0.0)], "relay rest state at the all-zero uic point");
    let wa = analysis::tran(&a, 0.02, 5e-6).unwrap_or_else(|d| panic!("{d:#?}"));
    // the release: NC closed, NO open; 0.05 ohm contact. NC breaks early in the travel (0.4 of it after pick),
    // at 2.594 ms; before that it is still closed, and NO is still open
    assert!(close(wave_at(&wa, "V(NO)", 4e-3), 0.0, 1e-4), "NO open before t_op: {}", wave_at(&wa, "V(NO)", 4e-3));
    assert!(close(wave_at(&wa, "V(NC)", 1.5e-3), 5.0 * 1000.0 / 1000.05, 1e-5), "NC closed at 1.5 ms: {}", wave_at(&wa, "V(NC)", 1.5e-3));
    // the operate, at t_op after the step at t = 0
    let make = rising_crossings(&wa, "V(NO)", 2.5);
    assert_eq!(make.len(), 1, "{make:?}");
    assert!((make[0] - 5e-3).abs() < 3e-5, "NO makes at {:.6}, want t_op = 5 ms after t = 0", make[0]);
    let brk = falling_crossings(&wa, "V(NC)", 2.5);
    assert_eq!(brk.len(), 1, "{brk:?}");
    assert!((brk[0] - t_nc).abs() < 3e-5, "NC opens at {:.6}, want {:.6}", brk[0], t_nc);
    assert!(close(wave_at(&wa, "V(NO)", 6e-3), 5.0 * 1000.0 / 1000.05, 1e-5));
    assert!(close(wave_at(&wa, "V(NC)", 6e-3), 0.0, 1e-4));
    // the same circuit from a solved rest operating point and the same 5 V step
    let b = relay_circuit(false);
    let wb = analysis::tran(&b, 0.02, 5e-6).unwrap_or_else(|d| panic!("{d:#?}"));
    let ts = [1e-4, 5e-4, 1e-3, 2e-3, 4e-3, 6e-3, 1e-2];
    let d = uic_vs_rest("relay", &wa, &wb, &["I(K1.coil+)", "V(NO)", "V(NC)"], &ts);
    assert!(d < 1e-4, "uic start differs from the solved rest operating point by {d}");
    for &t in &ts {
        assert_eq!(wave_at(&wa, "@K1[state]", t), wave_at(&wb, "@K1[state]", t), "relay state at {t} s");
    }
}

/// Latching relay (single coil, SPDT): set by a 5 V coil drive at t = 0; set time t_op, and the contact stays set.
#[test]
fn relay_latch_starts_at_its_state_param_from_uic() {
    let mk = |uic: bool| {
        build(
            &[
                ("VC", if uic { "vdc" } else { "vpulse" }, &["SET", "0"], src(5.0, uic)),
                ("C1", "cap", &["SET", "0"], cap(uic).to_string()),
                ("VS", "vdc", &["VS", "0"], r#"{"v":5}"#.into()),
                ("K1", "relay_latch", &["SET", "0", "VS", "NO", "NC"], "{}".into()),
                ("RNO", "res", &["NO", "0"], r#"{"r":1000}"#.into()),
                ("RNC", "res", &["NC", "0"], r#"{"r":1000}"#.into()),
            ],
            &[("K1", "single_coil")],
        )
    };
    let a = mk(true);
    let uic = readout_at_uic(&a, "K1");
    assert_eq!(uic[0], ("state".to_string(), 0.0), "latch rest state: {uic:?}");
    assert_eq!(uic[1], ("a".to_string(), 0.0));
    let wa = analysis::tran(&a, 0.02, 5e-6).unwrap_or_else(|d| panic!("{d:#?}"));
    let make = rising_crossings(&wa, "V(NO)", 2.5);
    assert_eq!(make.len(), 1, "{make:?}");
    // latch defaults: rcoil 125, lcoil 0.03, vpick 0.75*5, t_op 3 ms; t_rise = 0.03/125 ln 4, travel t_up = t_op - t_rise
    let t_rise = 0.03 / 125.0 * 4f64.ln();
    let t_op = t_rise + (3e-3 - t_rise);
    assert!((make[0] - t_op).abs() < 3e-5, "latch set at {:.6}, want {:.6}", make[0], t_op);
    assert!(close(wave_at(&wa, "V(NO)", 10e-3), 5.0 * 1000.0 / 1000.05, 1e-5));
    // set holds with the drive still on; and a rest operating point + the same step gives the same contact time
    let b = mk(false);
    let wb = analysis::tran(&b, 0.02, 5e-6).unwrap_or_else(|d| panic!("{d:#?}"));
    let d = uic_vs_rest("latch", &wa, &wb, &["V(NO)", "V(NC)"], &[1e-4, 1e-3, 2e-3, 4e-3, 10e-3]);
    assert!(d < 1e-4, "latch uic start differs from the solved rest operating point by {d}");
}

// ----------------------------------------------------------------------------------------------- SSR

fn ssr_dc(uic: bool) -> Circuit {
    build(
        &[
            ("VI", if uic { "vdc" } else { "vpulse" }, &["VI", "0"], src(5.0, uic)),
            ("C1", "cap", &["VI", "0"], cap(uic).to_string()),
            ("RI", "res", &["VI", "INP"], r#"{"r":390}"#.into()),
            ("K1", "ssr", &["INP", "0", "O1", "O2"], "{}".into()),
            ("VL", "vdc", &["VL", "0"], r#"{"v":12}"#.into()),
            ("RL", "res", &["VL", "O1"], r#"{"r":100}"#.into()),
            ("RG", "res", &["O2", "0"], r#"{"r":1e-3}"#.into()),
        ],
        &[("K1", "dc")],
    )
}

/// DC SSR, 5 V input on at t = 0: the output starts off (LED current 0 at the all-zero point) and closes t_on after
/// the LED current reaches if_on. on: 12 V over 100 + 0.1 + 0.001 ohm; off: through roff 10 Mohm.
#[test]
fn ssr_starts_off_from_uic_and_turns_on_after_t_on() {
    let a = ssr_dc(true);
    assert_eq!(readout_at_uic(&a, "K1"), vec![("state".to_string(), 0.0)], "SSR off at the all-zero uic point");
    let wa = analysis::tran(&a, 2e-3, 2e-6).unwrap_or_else(|d| panic!("{d:#?}"));
    let ioff = 12.0 / (100.0 + 1e7 + 1e-3);
    let ion = 12.0 / 100.101;
    let off = wave_at(&wa, "I(RL)", 5e-5).abs();
    assert!(off < 2.0 * ioff, "output on before t_on = 100 us: {off} A");
    let on = wave_at(&wa, "I(RL)", 2e-4);
    assert!(close_rel(on, ion, 2e-3), "output current {on} A, want {ion}");
    assert!(close(wave_at(&wa, "V(O1)", 2e-4), ion * 0.101, 2e-3), "on-state drop {}", wave_at(&wa, "V(O1)", 2e-4));
    // rest operating point + the same step
    let b = ssr_dc(false);
    let wb = analysis::tran(&b, 2e-3, 2e-6).unwrap_or_else(|d| panic!("{d:#?}"));
    let d = uic_vs_rest("ssr", &wa, &wb, &["I(RL)", "I(K1.in+)"], &[2e-5, 5e-5, 1e-4, 1.5e-4, 2e-4, 5e-4, 1e-3, 2e-3]);
    assert!(d < 2e-3 * ion, "SSR uic start differs from the solved rest operating point by {d} A");
}

/// AC SSR (triac output), 5 V input on at t = 0, 325 V 50 Hz load at a peak at t = 0 (phase 90): the input starts
/// at rest, the command is on after t_on = 100 us, but the triac only fires inside the zero-cross window
/// (|v_out| < vzc = 15 V), which opens at 4.85 ms; then it conducts to the current zero. It must not be conducting
/// at 2 ms (the all-zero point would have left it on).
#[test]
fn ssr_ac_starts_off_from_uic_and_fires_at_the_zero_crossing() {
    let mk = |uic: bool| {
        build(
            &[
                ("VI", if uic { "vdc" } else { "vpulse" }, &["VI", "0"], src(5.0, uic)),
                ("C1", "cap", &["VI", "0"], cap(uic).to_string()),
                ("RI", "res", &["VI", "INP"], r#"{"r":390}"#.into()),
                ("K1", "ssr", &["INP", "0", "O1", "O2"], "{}".into()),
                ("VL", "vsin", &["VL", "0"], r#"{"amp":325,"freq":50,"phase":90}"#.into()),
                ("RL", "res", &["VL", "O1"], r#"{"r":100}"#.into()),
                ("RG", "res", &["O2", "0"], r#"{"r":1e-3}"#.into()),
            ],
            &[("K1", "ac")],
        )
    };
    let a = mk(true);
    assert_eq!(readout_at_uic(&a, "K1"), vec![("state".to_string(), 0.0)], "AC SSR off at the all-zero uic point");
    let wa = analysis::tran(&a, 0.02, 2e-5).unwrap_or_else(|d| panic!("{d:#?}"));
    assert!(wave_at(&wa, "I(RL)", 2e-3).abs() < 1e-3, "conducting at 2 ms: {}", wave_at(&wa, "I(RL)", 2e-3));
    let t_on = wa.t.iter().zip(wave(&wa, "I(RL)")).find(|(_, &i)| i.abs() > 0.02).map(|(t, _)| *t).unwrap();
    assert!(t_on > 4.8e-3 && t_on < 5.2e-3, "triac fired at {t_on} s, want the 5 ms zero-cross window");
    // at 10 ms the line is at -325 V: -(325 - vtm) / (100 + ron + 1 mohm)
    assert!(close(-wave_at(&wa, "I(RL)", 10e-3), (325.0 - 1.0) / 100.101, 2e-3), "I(RL) at 10 ms = {}", wave_at(&wa, "I(RL)", 10e-3));
    let b = mk(false);
    let wb = analysis::tran(&b, 0.02, 2e-5).unwrap_or_else(|d| panic!("{d:#?}"));
    let d = uic_vs_rest("ssr ac", &wa, &wb, &["I(RL)", "@K1[state]"], &[1e-3, 2e-3, 4e-3, 5e-3, 6e-3, 10e-3, 15e-3]);
    assert!(d < 5e-2, "AC SSR uic start differs from the solved rest operating point by {d}");
}
// ----------------------------------------------------------------------------------------------- fuse / PPTC

/// Fast fuse: 10 A current source on at t = 0 (a current source is on at the all-zero point too: only the fuse is at
/// 0 V there), ic = 0 capacitor. It starts cold and melts by W = i^2 tau (1 - e^-t/tau), tau = i2t / itrip^2; the
/// hot resistance is r (1 + 3 W / i2t) and the current is fixed.
#[test]
fn fuse_starts_cold_from_uic_and_melts_on_the_i2t_law() {
    let (i, i2t, itrip) = (10.0, 0.7, 1.9);
    let tau = i2t / (itrip * itrip);
    let w_frac = |t: f64| i * i / (itrip * itrip) * (1.0 - (-t / tau).exp());
    let t_blow = -tau * (1.0 - i2t / (i * i * tau)).ln();
    let a = build(
        &[
            ("I1", "idc", &["A", "0"], format!(r#"{{"i":{i}}}"#)),
            ("C1", "cap", &["A", "0"], r#"{"c":1e-7,"ic":0}"#.into()),
            ("F1", "fuse", &["A", "0"], "{}".into()),
        ],
        &[("F1", "fast")],
    );
    let uic = readout_at_uic(&a, "F1");
    assert_eq!(uic, vec![("w".to_string(), 0.0), ("blown".to_string(), 0.0)], "fuse cold at the all-zero uic point");
    let wa = analysis::tran(&a, 0.02, 1e-5).unwrap_or_else(|d| panic!("{d:#?}"));
    // melting energy at 1 ms, against the closed form (the first trapezoid step starts from i = 0 at the zero point)
    let w1 = wave_at(&wa, "@F1[w]", 1e-3);
    assert!((w1 - w_frac(1e-3)).abs() < 3e-4, "@F1[w] at 1 ms = {w1}, want {:.6}", w_frac(1e-3));
    // cold at 5 ms (still closed), blown at 9 ms; the blow at the closed-form time
    assert_eq!(wave_at(&wa, "@F1[blown]", 5e-3), 0.0);
    assert_eq!(wave_at(&wa, "@F1[blown]", 9e-3), 1.0);
    let d = wa.diags.iter().find(|d| d.code == "W_FUSE_BLOWN").unwrap_or_else(|| panic!("{:?}", wa.diags));
    let tb = d.time.unwrap();
    assert!((tb - t_blow).abs() < 2e-3 * t_blow, "blew at {tb}, want {t_blow}");
    // voltage across the fuse from its hot resistance r(W) = 0.1 (1 + 3 W / i2t), at 5 ms
    let r5 = 0.1 * (1.0 + 3.0 * w_frac(5e-3));
    assert!(close(wave_at(&wa, "V(A)", 5e-3), i * r5, 2e-3), "V(A) at 5 ms = {}, want {}", wave_at(&wa, "V(A)", 5e-3), i * r5);
    // the cold start: an operating point over the fusing current is shown closed and cold (DEVICES_EXT A8), so the
    // solved rest operating point and the uic start must melt the fuse at the same time.
    let b = build(
        &[
            ("I1", "idc", &["A", "0"], format!(r#"{{"i":{i}}}"#)),
            ("C1", "cap", &["A", "0"], r#"{"c":1e-7}"#.into()),
            ("F1", "fuse", &["A", "0"], "{}".into()),
        ],
        &[("F1", "fast")],
    );
    let wb = analysis::tran(&b, 0.02, 1e-5).unwrap_or_else(|d| panic!("{d:#?}"));
    let dw = uic_vs_rest("fuse", &wa, &wb, &["@F1[w]", "V(A)"], &[1e-3, 2e-3, 4e-3, 5e-3]);
    assert!(dw < 5e-3, "fuse uic start differs from the solved rest operating point by {dw}");
}

/// PPTC, NTC, PTC and RTD: the thermal node is the rise over ambient, so at the all-zero uic point it is 0 K and the
/// part is at t_amb (25 C) with its cold R(T). A cold NTC (100 ohm, B3950) divider from 5 V through 100 ohm gives
/// 2.5 V; a 0 degC start would give 5 * 336 / 436 = 3.84 V. The PPTC is not tripped.
#[test]
fn thermal_parts_start_at_ambient_from_uic() {
    for (kind, variant, t_amb) in [("ntc", "sensor", 25.0), ("ptc", "switching", 25.0), ("rtd", "pt100", 25.0), ("pptc", "", 25.0)] {
        let mk = |uic: bool| {
            let mut parts: Vec<S> = vec![
                ("V1", if uic { "vdc" } else { "vpulse" }, &["VS", "0"], src(5.0, uic)),
                ("C1", "cap", &["VS", "0"], cap(uic).to_string()),
                ("R1", "res", &["VS", "A"], r#"{"r":100}"#.into()),
                ("X1", kind, &["A", "0"], format!(r#"{{"t_amb":{t_amb}}}"#)),
            ];
            if kind == "ntc" {
                parts[3].3 = format!(r#"{{"r25":100,"beta":3950,"t_amb":{t_amb}}}"#);
            }
            if kind == "ptc" {
                parts[3].3 = format!(r#"{{"r25":100,"t_amb":{t_amb}}}"#);
            }
            if kind == "rtd" {
                parts[3].3 = format!(r#"{{"r0":100,"t_amb":{t_amb}}}"#);
            }
            let vars: Vec<VS> = if variant.is_empty() { vec![] } else { vec![("X1", variant)] };
            build(&parts, &vars)
        };
        let a = mk(true);
        let uic = readout_at_uic(&a, "X1");
        let t = uic.iter().find(|(n, _)| n == "T").unwrap_or_else(|| panic!("{kind}: {uic:?}")).1;
        assert!((t - t_amb).abs() < 1e-9, "{kind}: thermal state at the uic point is {t} C, want ambient {t_amb} C");
        if kind == "pptc" {
            let tripped = uic.iter().find(|(n, _)| n == "tripped").unwrap().1;
            assert_eq!(tripped, 0.0, "PPTC tripped at rest");
        }
        // the cold divider: R(25 C) = r25 for the NTC at its reference and the PTC, the Callendar-Van Dusen value
        // 109.7347 ohm for the Pt100, and the untripped mean (r_min + r_max) / 2 = 0.21 ohm for the PPTC; a 0 degC
        // start would move the NTC to 336 ohm (V = 3.84 V) and the Pt100 to 100 ohm (V = 2.5 V)
        let wa = analysis::tran(&a, 0.05, 5e-5).unwrap_or_else(|d| panic!("{kind}: {d:#?}"));
        let v1 = wave_at(&wa, "V(A)", 1e-4);
        let r = match kind {
            "ntc" | "ptc" => 100.0,
            "rtd" => 100.0 * (1.0 + 3.9083e-3 * 25.0 - 5.775e-7 * 625.0),
            _ => 0.5 * (0.15 + 0.27),
        };
        let want = 5.0 * r / (100.0 + r);
        assert!(close(v1, want, 5e-3), "{kind}: V(A) at 0.1 ms = {v1}, want {want} (cold R at 25 C)");
        // solved rest operating point + the same step: the same cold start (the DC operating point of a thermistor
        // with this current settles warm, so this compares the two rest starts, not the DC steady state)
        let b = mk(false);
        let wb = analysis::tran(&b, 0.05, 5e-5).unwrap_or_else(|d| panic!("{kind}: {d:#?}"));
        let dv = uic_vs_rest(kind, &wa, &wb, &["V(A)"], &[1e-5, 1e-4, 1e-3, 1e-2, 0.05]);
        assert!(dv < 5e-3, "{kind}: uic start differs from the solved rest operating point by {dv} V");
    }
}

// ----------------------------------------------------------------------------------------------- self-heating

/// Self-heated diode, 5 V through 8.6 ohm with rth 100 K/W and cth 0.01 J/K: Tj starts at 25 C (not 0 C) and the
/// thermal state follows Cth dT/dt = P - (T - Ta)/Rth from the first point: 1 ms after the step Tj = Ta + P t / Cth
/// = 25 + 0.4894 * 1e-3 / 0.01 = 25.0489 K (tau = 1 s, so the loss over 1 ms is negligible: 0.5 %).
#[test]
fn selfheated_diode_starts_at_ambient_from_uic() {
    let mk = |uic: bool| {
        build(
            &[
                ("V1", if uic { "vdc" } else { "vpulse" }, &["V", "0"], src(5.0, uic)),
                ("C1", "cap", &["V", "0"], cap(uic).to_string()),
                ("R1", "res", &["V", "A"], r#"{"r":8.6}"#.into()),
                ("D1", "diode", &["A", "0"], r#"{"is":1e-12,"n":1.5,"rs":0.05,"rth_ja":100,"cth":0.01,"tamb":25}"#.into()),
            ],
            &[],
        )
    };
    let a = mk(true);
    assert_eq!(readout_at_uic(&a, "D1"), vec![("tj".to_string(), 25.0)], "diode junction at ambient at the all-zero uic point");
    let wa = analysis::tran(&a, 0.2, 1e-3).unwrap_or_else(|d| panic!("{d:#?}"));
    let v0 = wave_at(&wa, "V(A)", 1e-3);
    let p = v0 * (5.0 - v0) / 8.6;
    let tj1 = wave_at(&wa, "@D1[tj]", 1e-3);
    let want = 25.0 + p * 1e-3 / 0.01;
    assert!((tj1 - want).abs() < 5e-3, "Tj at 1 ms = {tj1}, want {want} (Ta + P t / Cth, P = {p} W)");
    // the junction is still near 25 C: the diode voltage is the cold one
    assert!((v0 - 1.0655).abs() < 2e-3, "V(A) at 1 ms = {v0} (cold diode)");
    assert!(tj1 > 25.03 && tj1 < 25.07, "Tj at 1 ms = {tj1}");
    // rest operating point + the same step
    let b = mk(false);
    let wb = analysis::tran(&b, 0.2, 1e-3).unwrap_or_else(|d| panic!("{d:#?}"));
    let d = uic_vs_rest("selfheat diode", &wa, &wb, &["V(A)", "@D1[tj]"], &[1e-4, 1e-3, 1e-2, 0.05, 0.1, 0.2]);
    assert!(d < 2e-3, "self-heated diode uic start differs from the solved rest operating point by {d}");
}

/// Self-heated LDO: 9 V in, 3.3 V out into 20 ohm, rth 40 K/W, cth 0.002 J/K. The junction starts at
/// 25 C (the IC blocks' ambient) and the regulator supplies the load; the uic start agrees with a rest operating
/// point followed by the same input step.
#[test]
fn selfheated_ldo_starts_at_ambient_from_uic() {
    let mk = |uic: bool| {
        build(
            &[
                ("V1", if uic { "vdc" } else { "vpulse" }, &["IN", "0"], src(9.0, uic)),
                ("C1", "cap", &["IN", "0"], cap(uic).to_string()),
                ("U1", "ldo", &["IN", "0", "OUT"], r#"{"vset":3.3,"rth_ja":40,"cth":0.002,"tamb":25}"#.into()),
                ("RL", "res", &["OUT", "0"], r#"{"r":20,"tol":0}"#.into()),
            ],
            &[],
        )
    };
    let a = mk(true);
    assert_eq!(ro_at_uic(&a, "U1", "tj"), 25.0, "LDO junction at ambient at the all-zero uic point");
    let wa = analysis::tran(&a, 0.05, 1e-5).unwrap_or_else(|d| panic!("{d:#?}"));
    assert!(close(wave_at(&wa, "V(OUT)", 0.05), 3.3, 1e-2), "V(OUT) = {}", wave_at(&wa, "V(OUT)", 0.05));
    // the junction is warming from 25 C, not from 0 C: Tj is between 25 and its rth steady value
    let tj = wave_at(&wa, "@U1[tj]", 0.05);
    assert!(tj > 25.0 && tj < 25.0 + 40.0 * 0.5, "Tj at 50 ms = {tj}");
    let b = mk(false);
    let wb = analysis::tran(&b, 0.05, 1e-5).unwrap_or_else(|d| panic!("{d:#?}"));
    let d = uic_vs_rest("selfheat ldo", &wa, &wb, &["V(OUT)", "@U1[tj]"], &[1e-4, 1e-3, 5e-3, 1e-2, 0.05]);
    assert!(d < 1e-2, "self-heated LDO uic start differs from the solved rest operating point by {d}");
}

/// Self-heated VDMOS (the export writes ngspice's thermal network): 10 V through 2 ohm, gate 4 V on at t = 0,
/// rth 1 + 20 K/W, cth 0.01 J/K, ta = 27 C.
/// - From an operating point (gate pulse at 1 ms) the engine and ngspice agree on V(D) and Tj.
/// - At a uic start the engine starts the junction at the ambient 27 C: at 1 ms Tj = 27 + P t / Cth = 27.074 C with
///   P = V(D) I(RD) of the 27 C operating point, and V(D) is the cold value. ngspice's `.tran ... uic` instead starts
///   the thermal node at 0 V = 0 C (V(TJ) 0.0039 at 20 us, V(D) 0.1369 against 0.1503), which is not a rest start;
///   the engine is right and ngspice is wrong there (the thermal network is not a capacitor with an IC).
#[test]
fn selfheat_vdmos_uic_and_ngspice() {
    bs_ngspice::require_ngspice!();
    let m = r#"{"vto":1.5,"kp":20,"vdmos":1,"lambda":0.01,"rd":0.007,"rs":0.003,"rg":1.5,"cgs":1.55e-9,"cgdmin":4e-11,"cgdmax":2.9e-9,"a":0.4,"is":1e-12,"cjo":1.4e-9,"vj":0.8,"m":0.5,"tt":8e-9,"rth_jc":1,"rth_ca":20,"cth":0.01}"#;
    // (1) dc start: gate pulse at 1 ms, no ic; engine against ngspice on the exported thermal network
    let dc = build(
        &[
            ("VDD", "vdc", &["VDD", "0"], r#"{"v":10}"#.into()),
            ("RD", "res", &["VDD", "D"], r#"{"r":2}"#.into()),
            ("VG", "vpulse", &["G", "0"], r#"{"v1":0,"v2":4,"delay":0.001,"rise":1e-6,"fall":1e-6,"width":1,"period":2}"#.into()),
            ("M1", "nmos", &["D", "G", "0"], m.into()),
        ],
        &[("M1", "power")],
    );
    let deck = bs_engine::export::to_spice_deck(&dc, &[".tran 2e-5 0.5 0 2e-5"]);
    let ng = bs_ngspice::run_ngspice(&deck, None).unwrap_or_else(|e| panic!("{} {} {:?}", e.message, e.fix, e.log));
    let wdc = analysis::tran(&dc, 0.5, 2e-5).unwrap_or_else(|d| panic!("{d:#?}"));
    for t in [0.05, 0.2, 0.5] {
        let (vd, ngd) = (wave_at(&wdc, "V(D)", t), ng_at(&ng, "V(D)", t));
        assert!((vd - ngd).abs() < 2e-4, "dc start V(D) at {t} s: engine {vd} ngspice {ngd}");
        let (tj, ngtj) = (wave_at(&wdc, "@M1[tj]", t), ng_at(&ng, "V(TJ_M1)", t));
        assert!((tj - ngtj).abs() < 5e-2, "dc start Tj at {t} s: engine {tj} ngspice {ngtj}");
    }
    // (2) uic start: vdc sources on at t = 0 and a cap ic = 0 on the supply
    let uic = build(
        &[
            ("VDD", "vdc", &["VDD", "0"], r#"{"v":10}"#.into()),
            ("C1", "cap", &["VDD", "0"], r#"{"c":1e-6,"ic":0}"#.into()),
            ("RD", "res", &["VDD", "D"], r#"{"r":2}"#.into()),
            ("VG", "vdc", &["G", "0"], r#"{"v":4}"#.into()),
            ("M1", "nmos", &["D", "G", "0"], m.into()),
        ],
        &[("M1", "power")],
    );
    assert_eq!(readout_at_uic(&uic, "M1"), vec![("tj".to_string(), 27.0)], "VDMOS junction at ambient at the all-zero uic point");
    let wu = analysis::tran(&uic, 0.5, 2e-5).unwrap_or_else(|d| panic!("{d:#?}"));
    // the cold operating point at 27 C: the same VDMOS without a thermal resistance (so .op leaves it at 27 C)
    let m_cold = m.replace(",\"rth_jc\":1,\"rth_ca\":20,\"cth\":0.01", "");
    let cold = build(
        &[
            ("VDD", "vdc", &["VDD", "0"], r#"{"v":10}"#.into()),
            ("RD", "res", &["VDD", "D"], r#"{"r":2}"#.into()),
            ("VG", "vdc", &["G", "0"], r#"{"v":4}"#.into()),
            ("M1", "nmos", &["D", "G", "0"], m_cold.into()),
        ],
        &[("M1", "power")],
    );
    let op = analysis::op(&cold).unwrap_or_else(|d| panic!("{d:#?}"));
    let (vds, id) = (v(&op, "D"), 10.0 / 2.0 - v(&op, "D") / 2.0);
    let p = vds * id;
    let want_tj = 27.0 + p * 1e-3 / 0.01;
    let tj1 = wave_at(&wu, "@M1[tj]", 1e-3);
    assert!((tj1 - want_tj).abs() < 5e-3, "uic start Tj at 1 ms = {tj1}, want {want_tj} (Ta + P t / Cth, P = {p} W)");
    assert!((wave_at(&wu, "V(D)", 1e-3) - vds).abs() < 1e-3, "uic start V(D) at 1 ms = {}, cold {vds}", wave_at(&wu, "V(D)", 1e-3));
    // same circuit from a rest operating point and the same step at t = 0: the uic start must agree
    let rest = build(
        &[
            ("VDD", "vpulse", &["VDD", "0"], r#"{"v1":0,"v2":10,"delay":0,"rise":1e-9,"width":1e9,"period":2e9}"#.into()),
            ("RD", "res", &["VDD", "D"], r#"{"r":2}"#.into()),
            ("VG", "vpulse", &["G", "0"], r#"{"v1":0,"v2":4,"delay":0,"rise":1e-9,"width":1e9,"period":2e9}"#.into()),
            ("M1", "nmos", &["D", "G", "0"], m.into()),
        ],
        &[("M1", "power")],
    );
    let wr = analysis::tran(&rest, 0.5, 2e-5).unwrap_or_else(|d| panic!("{d:#?}"));
    for t in [2e-5, 1e-3, 0.05, 0.2, 0.5] {
        assert!((wave_at(&wu, "@M1[tj]", t) - wave_at(&wr, "@M1[tj]", t)).abs() < 5e-3, "uic vs rest Tj at {t} s");
        assert!((wave_at(&wu, "V(D)", t) - wave_at(&wr, "V(D)", t)).abs() < 1e-3, "uic vs rest V(D) at {t} s");
    }
    // ngspice's uic starts the thermal node at 0 degC: the difference is ngspice's, not the engine's
    let deck_u = bs_engine::export::to_spice_deck(&uic, &[".tran 2e-5 0.5 0 2e-5"]);
    let ngu = bs_ngspice::run_ngspice(&deck_u, None).unwrap_or_else(|e| panic!("{} {} {:?}", e.message, e.fix, e.log));
    let ng_tj = ng_at(&ngu, "V(TJ_M1)", 2e-5);
    assert!(ng_tj < 0.1 && ng_at(&ng, "V(TJ_M1)", 0.5) > 40.0, "ngspice uic thermal node: {ng_tj} C at 20 us; the dc start is {}", ng_at(&ng, "V(TJ_M1)", 0.5));
    assert!((ng_at(&ngu, "V(D)", 2e-5) - 0.1369).abs() < 5e-3, "ngspice uic V(D) at 20 us = {} (its 0 C junction, not the 27 C one)", ng_at(&ngu, "V(D)", 2e-5));
}

/// The fuse and PPTC ngspice export is the cold / untripped resistance: at a uic start the engine's first points
/// (cold) agree with ngspice's deck. The melt and trip are engine-only by design (the deck is a fixed resistor).
#[test]
fn cold_fuse_agrees_with_ngspice_at_uic_start() {
    bs_ngspice::require_ngspice!();
    // 1 V through 100 ohm into a fast fuse: 10 mA, cold (W = i^2 tau (1 - e^-t/tau) = 5e-6 A^2 s, r rises by 2e-5)
    let c = build(
        &[
            ("V1", "vdc", &["VS", "0"], r#"{"v":1}"#.into()),
            ("C1", "cap", &["VS", "0"], r#"{"c":1e-7,"ic":0}"#.into()),
            ("R1", "res", &["VS", "A"], r#"{"r":100}"#.into()),
            ("F1", "fuse", &["A", "0"], r#"{"irated":1}"#.into()),
        ],
        &[("F1", "fast")],
    );
    let deck = bs_engine::export::to_spice_deck(&c, &[".tran 1e-6 1e-3 0 1e-6"]);
    let ng = bs_ngspice::run_ngspice(&deck, None).unwrap_or_else(|e| panic!("{} {} {:?}", e.message, e.fix, e.log));
    let w = analysis::tran(&c, 1e-3, 1e-6).unwrap_or_else(|d| panic!("{d:#?}"));
    for t in [1e-5, 1e-4, 1e-3] {
        let (va, ngv) = (wave_at(&w, "V(A)", t), ng_at(&ng, "V(A)", t));
        assert!((va - ngv).abs() < 2e-4, "cold fuse V(A) at {t} s: engine {va} ngspice {ngv}");
    }
    // and the PPTC export is its untripped Rref = (r_min + rmax)/2 = 0.21 ohm: 0.1 V across it is 0.476 mA, cold
    let c = build(
        &[
            ("V1", "vdc", &["VS", "0"], r#"{"v":0.1}"#.into()),
            ("C1", "cap", &["VS", "0"], r#"{"c":1e-7,"ic":0}"#.into()),
            ("X1", "pptc", &["VS", "0"], "{}".into()),
        ],
        &[],
    );
    let deck = bs_engine::export::to_spice_deck(&c, &[".tran 1e-6 1e-3 0 1e-6"]);
    let ng = bs_ngspice::run_ngspice(&deck, None).unwrap_or_else(|e| panic!("{} {} {:?}", e.message, e.fix, e.log));
    let w = analysis::tran(&c, 1e-3, 1e-6).unwrap_or_else(|d| panic!("{d:#?}"));
    let ip = wave_at(&w, "I(V1)", 1e-3).abs();
    assert!(close_rel(ip, 0.1 / 0.21, 5e-3), "PPTC current {ip} A");
    assert!(close_rel(ng_at(&ng, "I(V1)", 1e-3).abs(), ip, 5e-2), "ngspice PPTC current {}", ng_at(&ng, "I(V1)", 1e-3));
}
