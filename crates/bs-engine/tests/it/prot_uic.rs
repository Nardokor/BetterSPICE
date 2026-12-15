//! Protection parts (`devices/ext/prot.rs`) at a start from rest: a transient with an `ic` on a capacitor starts
//! like ngspice `.tran uic`, every node at 0 V and no operating point (`Engine::uic_start`). Each stateful part must
//! start from its rest state, not from a settled state read at the all-zero point.
use crate::common;
use bs_engine::analysis;
use bs_engine::*;
use common::*;

/// SCR: 12 V DC on the anode through 100 ohm, gate at 0 V, 1 nF on the gate with `ic` 0 (a uic start). The SCR is far
/// below vdrm = 600 V and has no gate current, so it must stay off. At a uic start every node is at 0 V at t = 0:
/// the first step is an ideal-source step, not a dv/dt the part was driven through. The secant from that all-zero
/// point used to be taken as the dv/dt: with maxStep 1e-5 the first step was short enough that 12 V / h exceeded
/// dvdt_crit = 50 V/us and the SCR latched at t = 0 (V(a) = 0.97 V), while with maxStep 1e-3 it stayed off (12 V) -
/// the maximum step decided whether the SCR fired. A gate pulse at 1 ms still fires it.
#[test]
fn scr_does_not_fire_on_the_all_zero_uic_point() {
    for ms in [1e-5f64, 1e-3f64] {
        let c = net(&[
            ("VA", "vdc", &["va", "0"], r#"{"v":12}"#),
            ("RA", "res", &["va", "a"], r#"{"r":100}"#),
            ("RG", "res", &["g", "0"], r#"{"r":1e5}"#),
            ("C1", "cap", &["g", "0"], r#"{"c":1e-9,"ic":0}"#),
            ("X1", "scr", &["a", "0", "g"], "{}"),
        ]);
        let w = analysis::tran(&c, 0.2, ms).unwrap_or_else(|d| panic!("{d:#?}"));
        let st = wave_at(&w, "@X1[state]", 1e-3);
        assert_eq!(st, 0.0, "max step {ms}: the SCR latched at the uic start (state {st})");
        let va = wave_at(&w, "V(a)", 1e-3);
        assert!(close(va, 12.0, 1e-2), "max step {ms}: V(a) at 1 ms = {va}");
        let vend = wave_at(&w, "V(a)", 0.2);
        assert!(close(vend, 12.0, 1e-2), "max step {ms}: V(a) at 0.2 s = {vend}");
    }
    // a gate pulse after the start still turns it on, and it holds
    let c = net(&[
        ("VA", "vdc", &["va", "0"], r#"{"v":12}"#),
        ("RA", "res", &["va", "a"], r#"{"r":100}"#),
        ("VG", "vpulse", &["gsrc", "0"], r#"{"v1":0,"v2":5,"delay":1e-3,"rise":1e-6,"width":2e-3,"period":10}"#),
        ("RGS", "res", &["gsrc", "g"], r#"{"r":1000}"#),
        ("RG", "res", &["g", "0"], r#"{"r":1e5}"#),
        ("C1", "cap", &["g", "0"], r#"{"c":1e-9,"ic":0}"#),
        ("X1", "scr", &["a", "0", "g"], "{}"),
    ]);
    let w = analysis::tran(&c, 2e-3, 1e-5).unwrap_or_else(|d| panic!("{d:#?}"));
    assert_eq!(wave_at(&w, "@X1[state]", 0.5e-3), 0.0, "before the gate pulse");
    assert_eq!(wave_at(&w, "@X1[state]", 1.5e-3), 1.0, "after the gate pulse");
    let va = wave_at(&w, "V(a)", 0.5e-3);
    assert!(va > 11.8, "V(a) before the gate pulse: {va}");
    let va = wave_at(&w, "V(a)", 1.5e-3);
    assert!(va < 2.0, "V(a) after the gate pulse: {va}");
}

/// GDT from rest: the impulse spark-over is a secant over a fixed 100 ns window of accepted history. At a uic start
/// the all-zero point is the first history point; the first step's dv/dt raises the spark-over only inside that
/// window, and after it the gap fires at the DC level, as a transient from the operating point does:
/// - 100 V DC through 100 ohm: crosses v_spark 90 V; with 0.37 A through 100 ohm it holds in glow at v_glow 63 V;
/// - 140 V DC: 1.25 A, arc at 15 V (at both max steps);
/// - a 1 kV/s ramp from rest: fires at 90 (1 + 0.1 log10(10)) = 99 V and arcs at the end.
#[test]
fn gdt_spark_over_at_a_uic_start() {
    // 100 V DC: glow at 63.18 V (v_glow 63 V + 0.5 ohm * 0.37 A)
    let c = net(&[
        ("V1", "vdc", &["src", "0"], r#"{"v":100}"#),
        ("R1", "res", &["src", "a"], r#"{"r":100}"#),
        ("C1", "cap", &["src", "0"], r#"{"c":1e-9,"ic":0}"#),
        ("G1", "gdt", &["a", "0"], "{}"),
    ]);
    let w = analysis::tran(&c, 0.02, 1e-4).unwrap_or_else(|d| panic!("{d:#?}"));
    assert_eq!(wave_at(&w, "@G1[state]", 0.5e-3), 1.0, "glow mode");
    let va = wave_at(&w, "V(a)", 0.5e-3);
    assert!(close(va, 63.184, 1e-2), "V(a) in glow: {va}");
    // 140 V DC: arc at 15.62 V, at both max steps
    for ms in [1e-5f64, 1e-3f64] {
        let c = net(&[
            ("V1", "vdc", &["src", "0"], r#"{"v":140}"#),
            ("R1", "res", &["src", "a"], r#"{"r":100}"#),
            ("C1", "cap", &["src", "0"], r#"{"c":1e-9,"ic":0}"#),
            ("G1", "gdt", &["a", "0"], "{}"),
        ]);
        let w = analysis::tran(&c, 0.2, ms).unwrap_or_else(|d| panic!("{d:#?}"));
        assert_eq!(wave_at(&w, "@G1[state]", 0.1), 2.0, "arc mode, max step {ms}");
        let va = wave_at(&w, "V(a)", 0.1);
        assert!(close(va, 15.622, 1e-2), "V(a) in arc at max step {ms}: {va}");
    }
    // a 1 kV/s ramp from rest fires at 99 V and arcs at the end
    let c = net(&[
        ("V1", "vpwl", &["src", "0"], r#"{"points":[[0,0],[0.2,200]]}"#),
        ("R1", "res", &["src", "a"], r#"{"r":100}"#),
        ("C1", "cap", &["a", "0"], r#"{"c":1e-9,"ic":0}"#),
        ("G1", "gdt", &["a", "0"], "{}"),
    ]);
    let w = analysis::tran(&c, 0.2, 1e-4).unwrap_or_else(|d| panic!("{d:#?}"));
    let vmax = wave(&w, "V(a)").iter().cloned().fold(0.0, f64::max);
    assert!(vmax > 97.0 && vmax < 101.0, "spark-over {vmax} V");
    assert!(close(wave_at(&w, "V(a)", 0.2), 15.9204, 1e-2), "{}", wave_at(&w, "V(a)", 0.2));
    assert_eq!(wave_at(&w, "@G1[state]", 0.2), 2.0, "arc at the end");
}

/// MOV and bridge rectifier from rest (no state read from the all-zero point):
/// - MOV: 700 V through 10 ohm into the varistor (v1ma 470) || 1 uF (ic 0): V(OUT) 442.4 V at 10 us, clamped to
///   635.9 V from 100 us on; absorbed energy 3.94 J, below e_max 10 J;
/// - bridge: 12 V peak 50 Hz (phase 90 deg) through 5 ohm into a bridge with 1 mF (ic 0) || 100 ohm: 8.40 V output,
///   no average-current rating warning (the inrush is averaged over 0.2 s).
#[test]
fn mov_and_bridge_start_from_rest_at_a_uic_start() {
    let c = net(&[
        ("V1", "vdc", &["src", "0"], r#"{"v":700}"#),
        ("R1", "res", &["src", "out"], r#"{"r":10}"#),
        ("C1", "cap", &["out", "0"], r#"{"c":1e-6,"ic":0}"#),
        ("U1", "mov", &["out", "0"], r#"{"v1ma":470}"#),
    ]);
    let w = analysis::tran(&c, 2e-3, 1e-6).unwrap_or_else(|d| panic!("{d:#?}"));
    let v10 = wave_at(&w, "V(out)", 10e-6);
    assert!(close(v10, 442.39, 2e-2), "V(out) at 10 us: {v10}");
    for t in [100e-6, 1e-3] {
        let v = wave_at(&w, "V(out)", t);
        assert!(close(v, 635.90, 2e-2), "V(out) at {t}: {v}");
    }
    let e = wave_at(&w, "@U1[energy]", 1e-3);
    assert!(close(e, 3.942, 2e-2), "energy at 1 ms: {e} J");
    assert!(!w.diags.iter().any(|d| d.code == "W_RATING"), "{:?}", w.diags);

    let c = net(&[
        ("V1", "vsin", &["src", "0"], r#"{"amp":12,"freq":50,"phase":90}"#),
        ("R1", "res", &["src", "ac1"], r#"{"r":5}"#),
        ("U1", "bridge", &["ac1", "0", "p", "n"], "{}"),
        ("C1", "cap", &["p", "n"], r#"{"c":1e-3,"ic":0}"#),
        ("RL", "res", &["p", "n"], r#"{"r":100}"#),
        ("RG", "res", &["n", "0"], r#"{"r":1e9}"#),
    ]);
    let w = analysis::tran(&c, 0.2, 1e-4).unwrap_or_else(|d| panic!("{d:#?}"));
    let vo = wave_at(&w, "V(p)", 0.2) - wave_at(&w, "V(n)", 0.2);
    assert!(close(vo, 8.3995, 2e-2), "bridge output at 0.2 s: {vo}");
    assert!(!w.diags.iter().any(|d| d.code == "W_RATING"), "{:?}", w.diags);
}

/// CRD and triac from rest: at the all-zero point the CRD has 0 V (its Newton state `vlast` is 0, the same point)
/// and the triac has no gate current and 0 V; after the first transient point the CRD regulates 10.23 mA into
/// 100 ohm (V(k) = 1.023 V) and the triac's 12 V through 100 ohm stays off (no dv/dt trigger in the triac; 12 V is
/// far below vdrm 600 V).
#[test]
fn crd_and_triac_start_from_rest_at_a_uic_start() {
    let c = net(&[
        ("V1", "vdc", &["v", "0"], r#"{"v":24}"#),
        ("C1", "cap", &["v", "0"], r#"{"c":1e-6,"ic":0}"#),
        ("D1", "crd", &["v", "k"], "{}"),
        ("RL", "res", &["k", "0"], r#"{"r":100}"#),
    ]);
    let w = analysis::tran(&c, 2e-3, 1e-5).unwrap_or_else(|d| panic!("{d:#?}"));
    let vk = wave_at(&w, "V(k)", 1e-3);
    assert!(close(vk, 1.023, 2e-2), "V(k): {vk}");

    let c = net(&[
        ("V1", "vdc", &["src", "0"], r#"{"v":12}"#),
        ("R1", "res", &["src", "m2"], r#"{"r":100}"#),
        ("RG", "res", &["g", "0"], r#"{"r":1e5}"#),
        ("C1", "cap", &["g", "0"], r#"{"c":1e-9,"ic":0}"#),
        ("X1", "triac", &["0", "m2", "g"], "{}"),
    ]);
    let w = analysis::tran(&c, 2e-3, 1e-5).unwrap_or_else(|d| panic!("{d:#?}"));
    assert_eq!(wave_at(&w, "@X1[state]", 1e-3), 0.0, "triac state");
    let vm2 = wave_at(&w, "V(m2)", 1e-3);
    assert!(close(vm2, 12.0, 1e-2), "V(m2): {vm2}");
}
