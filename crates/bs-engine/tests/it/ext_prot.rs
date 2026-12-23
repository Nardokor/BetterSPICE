//! bridge, diode2, esd, tvs_bi, crd, scr, triac, diac, mov, gdt (DEVICES_EXT B2).
use crate::common;
use bs_engine::analysis;
use bs_engine::*;
use common::*;

type P<'a> = (&'a str, &'a str, &'a [&'a str], &'a str);

fn op_of(parts: &[P], var: &[(&str, &str)]) -> OpResult {
    analysis::op(&net_var(parts, var)).unwrap_or_else(|d| panic!("{d:#?}"))
}

#[test]
fn bridge_and_dual_diodes() {
    // 12 V DC into ac1 (ac2 = ground = -): output through one diode... and back through another
    let op = op_of(&[("V1", "vdc", &["ac1", "ac2"], r#"{"v":12}"#), ("B1", "bridge", &["ac1", "ac2", "p", "m"], "{}"), ("RL", "res", &["p", "m"], r#"{"r":100}"#), ("RG", "res", &["m", "0"], r#"{"r":1e9}"#), ("RG2", "res", &["ac2", "0"], r#"{"r":1e9}"#)], &[]);
    let vl = v(&op, "p") - v(&op, "m");
    // two diode drops at ~0.1 A (vf 1.0 at 1 A, n 1.8: 1.0 + 1.8 VT ln 0.1 = 0.893 each)
    let vd = 1.0 + 1.8 * 0.025865 * (0.1f64).ln();
    assert!(close(vl, 12.0 - 2.0 * vd, 2e-2), "{vl}");
    // BAV70-style common cathode: each anode at 5 V through 1 k, 4.3 mA each
    let op = op_of(&[("V1", "vdc", &["v", "0"], r#"{"v":5}"#), ("R1", "res", &["v", "a1"], r#"{"r":1000}"#), ("R2", "res", &["v", "a2"], r#"{"r":1000}"#), ("D1", "diode2", &["a1", "a2", "k"], "{}"), ("RK", "res", &["k", "0"], r#"{"r":1e-3}"#)], &[("D1", "cc")]);
    let vd = v(&op, "a1") - v(&op, "k");
    assert!(vd > 0.65 && vd < 0.78, "{vd}");
    // BAV99 series: reverse on the top diode blocks
    let op = op_of(&[("V1", "vdc", &["v", "0"], r#"{"v":-5}"#), ("R1", "res", &["v", "a"], r#"{"r":1000}"#), ("D1", "diode2", &["a", "mid", "0"], "{}"), ("RM", "res", &["mid", "0"], r#"{"r":1e6}"#)], &[("D1", "series")]);
    assert!(v(&op, "a") < -4.99);
}

#[test]
fn esd_steering_and_tvs() {
    // io driven to 20 V through 100 ohm with vbus at 5 V: steering diode clamps near 5.7 V
    let op = op_of(
        &[("VB", "vdc", &["vbus", "0"], r#"{"v":5}"#), ("VS", "vdc", &["s", "0"], r#"{"v":20}"#), ("RS", "res", &["s", "io1"], r#"{"r":100}"#), ("U1", "esd", &["io1", "io2", "vbus", "0"], "{}"), ("R2", "res", &["io2", "0"], r#"{"r":1e6}"#)],
        &[("U1", "2ch_vbus")],
    );
    assert!(v(&op, "io1") > 5.6 && v(&op, "io1") < 6.2, "{}", v(&op, "io1"));
    // single TVS: clamps at vbr + rdyn i (rdyn = (12 - 6.5)/5 = 1.1)
    let op = op_of(&[("VS", "vdc", &["s", "0"], r#"{"v":20}"#), ("RS", "res", &["s", "io"], r#"{"r":10}"#), ("U1", "esd", &["io", "0"], "{}")], &[("U1", "1ch")]);
    let vio = v(&op, "io");
    let i = (20.0 - vio) / 10.0;
    assert!(close(vio, 6.5 + 1.1 * i, 2e-2), "{vio} {i}");
    // bidirectional TVS diode variant
    for vs in [10.0, -10.0] {
        let sv = format!(r#"{{"v":{vs}}}"#);
        let op = op_of(&[("VS", "vdc", &["s", "0"], &sv), ("RS", "res", &["s", "a"], r#"{"r":100}"#), ("D1", "diode", &["a", "0"], "{}")], &[("D1", "tvs_bi")]);
        let va = v(&op, "a");
        let i = (vs - va) / 100.0;
        assert!(close(va.abs(), 6.8 + 0.5 * i.abs(), 1e-2), "{va}");
    }
}

#[test]
fn crd_regulates_current() {
    let op = op_of(&[("V1", "vdc", &["v", "0"], r#"{"v":24}"#), ("D1", "crd", &["v", "k"], "{}"), ("RL", "res", &["k", "0"], r#"{"r":100}"#)], &[]);
    let i = v(&op, "k") / 100.0;
    // ~ ip (1 + v/1000) at v ~ 23 V
    assert!(close_rel(i, 10e-3 * (1.0 + 23.0 / 1000.0), 1e-2), "{i}");
}

#[test]
fn scr_latches_and_drops_out() {
    let c = net(&[
        ("VA", "vpwl", &["va", "0"], r#"{"points":[[0,12],[5e-3,12],[5.1e-3,0],[6e-3,0],[6.1e-3,12]]}"#),
        ("RA", "res", &["va", "a"], r#"{"r":100}"#),
        ("VG", "vpulse", &["vg", "0"], r#"{"v1":0,"v2":5,"delay":1e-3,"rise":1e-6,"fall":1e-6,"width":1e-4,"period":1}"#),
        ("RG", "res", &["vg", "g"], r#"{"r":1000}"#),
        ("X1", "scr", &["a", "0", "g"], "{}"),
    ]);
    let w = analysis::tran(&c, 8e-3, 2e-5).unwrap();
    assert!(wave_at(&w, "V(a)", 0.9e-3) > 11.9);
    // on after the gate pulse, stays on after it
    assert!(wave_at(&w, "V(a)", 3e-3) < 1.5, "{}", wave_at(&w, "V(a)", 3e-3));
    // anode supply interrupted: off, and stays off when it returns
    assert!(wave_at(&w, "V(a)", 7.5e-3) > 11.9, "{}", wave_at(&w, "V(a)", 7.5e-3));
}

#[test]
fn triac_gate_pulse_conducts_to_zero_cross() {
    let c = net(&[
        ("VL", "vsin", &["vl", "0"], r#"{"amp":325,"freq":50}"#),
        ("RL", "res", &["vl", "m2"], r#"{"r":1000}"#),
        ("VG", "vpulse", &["vg", "0"], r#"{"v1":0,"v2":5,"delay":3e-3,"rise":1e-6,"fall":1e-6,"width":1e-4,"period":1}"#),
        ("RG", "res", &["vg", "g"], r#"{"r":100}"#),
        ("X1", "triac", &["0", "m2", "g"], "{}"),
    ]);
    let w = analysis::tran(&c, 0.02, 2e-5).unwrap();
    let il = |t: f64| wave_at(&w, "I(RL)", t);
    assert!(il(2.5e-3).abs() < 1e-3);
    assert!(il(6e-3) > 0.2, "{}", il(6e-3));
    assert!(il(15e-3).abs() < 1e-3, "{}", il(15e-3));
}

/// A three-quadrant triac (quadrants 123, the default) held on by a steady positive gate current conducts the positive
/// half cycles (quadrant 1) and is blocked in the negative ones (quadrant 4) at every step. With a step longer than
/// the holding window around the zero crossing (1 kW heater: 6 A peak, ih 15 mA, about 16 us) the current went from
/// +0.2 A to -0.2 A without a point below ih and the triac stayed on through the negative half cycle (100 us), where
/// 20 us blocked it (examples agent repro_triac_step.bsc).
#[test]
fn triac_quadrant_4_is_blocked_at_any_step() {
    let c = net(&[
        ("VL", "vsin", &["vl", "0"], r#"{"amp":325,"freq":50}"#),
        ("RH", "res", &["vl", "m2"], r#"{"r":52.9}"#),
        ("VG", "vdc", &["vg", "0"], r#"{"v":12}"#),
        ("RG", "res", &["vg", "g"], r#"{"r":1000}"#),
        ("X1", "triac", &["0", "m2", "g"], r#"{"igt":0.01,"ih":0.015,"vtm":1.5,"quadrants":"123"}"#),
    ]);
    for ms in [2e-5, 1e-4, 5e-4] {
        let w = analysis::tran(&c, 0.06, ms).unwrap_or_else(|d| panic!("{d:#?}"));
        let i = wave(&w, "I(RH)");
        let (hi, lo) = i.iter().fold((f64::MIN, f64::MAX), |(a, b), &x| (a.max(x), b.min(x)));
        assert!(hi > 6.0, "max step {ms}: positive half cycles conduct ({hi} A)");
        assert!(lo > -0.01, "max step {ms}: the negative half cycles are blocked ({lo} A)");
    }
}

/// An AC switch that triggers on negative gate current only (quadrants 23): a positive gate leaves it off in both half
/// cycles, a negative gate turns it on in both.
#[test]
fn triac_triggers_only_in_the_listed_quadrants() {
    for (vg, on) in [(12.0, false), (-12.0, true)] {
        let c = net(&[
            ("VL", "vsin", &["vl", "0"], r#"{"amp":325,"freq":50}"#),
            ("RH", "res", &["vl", "m2"], r#"{"r":1000}"#),
            ("VG", "vdc", &["vg", "0"], &format!(r#"{{"v":{vg}}}"#)),
            ("RG", "res", &["vg", "g"], r#"{"r":500}"#),
            ("X1", "triac", &["0", "m2", "g"], r#"{"igt":0.01,"ih":0.015,"vtm":1.5,"quadrants":"23"}"#),
        ]);
        let w = analysis::tran(&c, 0.02, 2e-5).unwrap_or_else(|d| panic!("{d:#?}"));
        for t in [5e-3, 15e-3] {
            let i = wave_at(&w, "I(RH)", t).abs();
            assert_eq!(i > 0.3, on, "gate {vg} V, {t} s: {i} A");
        }
    }
}

/// The two holding currents: triggered by a gate pulse, the triac at 6 mA stays on with MT2 negative (ih_neg 4 mA) and goes
/// off with MT2 positive (ih 9 mA).
#[test]
fn triac_holding_current_per_direction() {
    for (v, on) in [(10.0, false), (-10.0, true)] {
        let c = net(&[
            ("VM", "vdc", &["vm", "0"], &format!(r#"{{"v":{v}}}"#)),
            ("RM", "res", &["vm", "m2"], r#"{"r":1500}"#),
            ("VG", "vpwl", &["vg", "0"], r#"{"points":[[0,0],[0.001,0],[0.0011,-12],[0.002,-12],[0.0021,0]]}"#),
            ("RG", "res", &["vg", "g"], r#"{"r":500}"#),
            ("X1", "triac", &["0", "m2", "g"], r#"{"igt":0.01,"ih":0.009,"ih_neg":0.004,"vtm":1.5}"#),
        ]);
        let w = analysis::tran(&c, 5e-3, 1e-5).unwrap_or_else(|d| panic!("{d:#?}"));
        assert!(wave_at(&w, "I(RM)", 1.9e-3).abs() > 5e-3, "{v} V: triggered");
        assert_eq!(wave_at(&w, "I(RM)", 4.5e-3).abs() > 5e-3, on, "{v} V: after the gate pulse");
    }
}

#[test]
fn diac_breakover_and_mov_and_gdt() {
    // ramp 0 -> 50 V over 50 ms through 10 k: breaks over at 32 V, folds back to ~26 V
    let c = net(&[("V1", "vpwl", &["v", "0"], r#"{"points":[[0,0],[0.05,50]]}"#), ("R1", "res", &["v", "a"], r#"{"r":10000}"#), ("D1", "diac", &["a", "0"], "{}")]);
    let w = analysis::tran(&c, 0.05, 1e-4).unwrap();
    let vmax = wave(&w, "V(a)").iter().cloned().fold(0.0, f64::max);
    assert!(vmax > 31.5 && vmax < 33.0, "{vmax}");
    let vend = wave_at(&w, "V(a)", 0.05);
    let i = (50.0 - vend) / 1e4;
    assert!(close(vend, 26.0 + 5.0 * i, 2e-2), "{vend}");
    // MOV: 1 mA at v1ma
    let op = op_of(&[("I1", "idc", &["a", "0"], r#"{"i":1e-3}"#), ("M1", "mov", &["a", "0"], "{}")], &[]);
    assert!(close(v(&op, "a"), 470.0 + 1e-3, 1e-3), "{}", v(&op, "a"));
    // 10 mA: (10)^(1/30) higher
    let op = op_of(&[("I1", "idc", &["a", "0"], r#"{"i":1e-2}"#), ("M1", "mov", &["a", "0"], "{}")], &[]);
    assert!(close(v(&op, "a"), 470.0 * 10f64.powf(1.0 / 30.0) + 0.01, 1e-3), "{}", v(&op, "a"));
    // GDT: slow ramp (1 kV/s): sparks near 90 (1 + 0.1 log10(10)) = 99 V, then arcs at ~15 V
    let c = net(&[("V1", "vpwl", &["v", "0"], r#"{"points":[[0,0],[0.2,200]]}"#), ("R1", "res", &["v", "a"], r#"{"r":100}"#), ("G1", "gdt", &["a", "0"], "{}")]);
    let w = analysis::tran(&c, 0.2, 1e-4).unwrap();
    let vmax = wave(&w, "V(a)").iter().cloned().fold(0.0, f64::max);
    assert!(vmax > 97.0 && vmax < 101.0, "{vmax}");
    let vend = wave_at(&w, "V(a)", 0.2);
    // arc: 15 V + 0.5 ohm * (200 - 15) / 100.5 A
    assert!(close(vend, 15.0 + 0.5 * 185.0 / 100.5, 1e-2), "{vend}");
}

/// GDT glow mode: after sparking the gap glows at v_glow (0.7 v_spark = 63 V) while the
/// current stays below i_glow (0.5 A) and goes to the 15 V arc above it.
#[test]
fn gdt_glow_then_arc() {
    for (vend, glow) in [(200.0, true), (400.0, false)] {
        let pts = format!(r#"{{"points":[[0,0],[0.2,{vend}]]}}"#);
        let c = net(&[("V1", "vpwl", &["v", "0"], &pts), ("R1", "res", &["v", "a"], r#"{"r":400}"#), ("G1", "gdt", &["a", "0"], "{}")]);
        let w = analysis::tran(&c, 0.2, 1e-4).unwrap();
        let va = wave_at(&w, "V(a)", 0.2);
        if glow {
            let i = (vend - 63.0) / 400.5;
            assert!(close(va, 63.0 + 0.5 * i, 1e-2), "glow {va}");
        } else {
            assert!(va < 17.0, "arc {va}");
        }
    }
}

/// GDT as a neon-lamp relaxation oscillator (150 V, 10 M, 1 nF, 1 k): the frequency must not depend on the step. The
/// model's own equations integrated with a stiff solver to 1e-10 give 249.634 Hz (fires at 104.873 V, low point
/// 82.742 V). Before the fixed dv/dt window and the edge step limit: 242.8 Hz at 50 us, 245.9 Hz at 1 us, 249.6 Hz at 50 ns.
#[test]
fn gdt_relaxation_frequency_step_independent() {
    let c = net(&[
        ("V1", "vdc", &["s", "0"], r#"{"v":150}"#),
        ("R1", "res", &["s", "cap"], r#"{"r":1e7}"#),
        ("C1", "cap", &["cap", "0"], r#"{"c":1e-9}"#),
        ("G1", "gdt", &["cap", "load"], "{}"),
        ("RL", "res", &["load", "0"], r#"{"r":1000}"#),
    ]);
    let mut fs = Vec::new();
    for h in [50e-6, 1e-6] {
        let w = analysis::tran(&c, 0.03, h).unwrap();
        let tc: Vec<f64> = rising_crossings(&w, "V(cap)", 95.0).into_iter().filter(|&t| t > 0.01).collect();
        assert!(tc.len() >= 4, "{tc:?}");
        let f = (tc.len() - 1) as f64 / (tc[tc.len() - 1] - tc[0]);
        let vmin = wave(&w, "V(cap)").iter().zip(&w.t).filter(|(_, &t)| t > 0.01).map(|(v, _)| *v).fold(f64::MAX, f64::min);
        assert!(close(f, 249.634, 5e-4), "step {h}: {f} Hz");
        assert!(close(vmin, 82.742, 2e-4), "step {h}: low point {vmin}");
        fs.push(f);
    }
    assert!(close(fs[0], fs[1], 1e-4), "{fs:?}");
}

/// audit-ext EXT-03: the working voltage sets the clamp (VBR 1.3 x, VC 2.4 x VRWM) unless VBR / VC are given.
#[test]
fn esd_clamp_follows_vrwm() {
    let op = op_of(&[("VS", "vdc", &["s", "0"], r#"{"v":60}"#), ("RS", "res", &["s", "io"], r#"{"r":1000}"#), ("U1", "esd", &["io", "0"], r#"{"vrwm":24}"#)], &[("U1", "1ch")]);
    let vio = v(&op, "io");
    // vbr 31.2 V, rdyn (57.6 - 31.2) / 5 = 5.28 ohm at ~29 mA
    assert!(vio > 31.0 && vio < 31.6, "{vio}");
    let op = op_of(&[("VS", "vdc", &["s", "0"], r#"{"v":60}"#), ("RS", "res", &["s", "io"], r#"{"r":1000}"#), ("U1", "esd", &["io", "0"], r#"{"vrwm":24,"vbr":26.7}"#)], &[("U1", "1ch")]);
    assert!(v(&op, "io") > 26.6 && v(&op, "io") < 27.0, "{}", v(&op, "io"));
}

/// audit-ext EXT-04: a bridge warns once its average output current passes irated.
#[test]
fn bridge_warns_above_irated() {
    let parts: Vec<P> = vec![("V1", "vsin", &["ac1", "ac2"], r#"{"amp":17,"freq":50}"#), ("B1", "bridge", &["ac1", "ac2", "p", "m"], r#"{"irated":1}"#), ("RL", "res", &["p", "m"], r#"{"r":5}"#), ("RG", "res", &["m", "0"], r#"{"r":1e9}"#), ("RG2", "res", &["ac2", "0"], r#"{"r":1e9}"#)];
    let w = analysis::tran(&net_var(&parts, &[]), 0.6, 1e-4).unwrap();
    assert!(w.diags.iter().any(|d| d.code == "W_RATING" && d.message.contains("B1")), "{:?}", w.diags);
    // 0.3 A average on a 1 A bridge: no warning
    let parts: Vec<P> = vec![("V1", "vsin", &["ac1", "ac2"], r#"{"amp":17,"freq":50}"#), ("B1", "bridge", &["ac1", "ac2", "p", "m"], r#"{"irated":1}"#), ("RL", "res", &["p", "m"], r#"{"r":50}"#), ("RG", "res", &["m", "0"], r#"{"r":1e9}"#), ("RG2", "res", &["ac2", "0"], r#"{"r":1e9}"#)];
    let w = analysis::tran(&net_var(&parts, &[]), 0.6, 1e-4).unwrap();
    assert!(!w.diags.iter().any(|d| d.code == "W_RATING"), "{:?}", w.diags);
}
