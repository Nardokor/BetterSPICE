//! boostic, charger, batprot, psu_module, hbridge2, stepdrv (DEVICES_EXT B3, B5).
use crate::common;
use bs_engine::analysis;
use bs_engine::*;
use common::*;

type P<'a> = (&'a str, &'a str, &'a [&'a str], &'a str);

fn op_of(parts: &[P], var: &[(&str, &str)]) -> OpResult {
    analysis::op(&net_var(parts, var)).unwrap_or_else(|d| panic!("{d:#?}"))
}

#[test]
fn boost_3v7_to_5v() {
    // MT3608-style: SW, GND, FB, EN, VIN; FB divider 73.3 k / 10 k for 5 V at vref 0.6
    let c = net_var(
        &[
            ("V1", "vdc", &["vin", "0"], r#"{"v":3.7}"#),
            ("L1", "ind", &["vin", "sw"], r#"{"l":22e-6}"#),
            ("U1", "boostic", &["sw", "0", "fb", "vin", "vin"], r#"{"fsw":500e3,"ss_time":2e-4}"#),
            ("D1", "diode", &["sw", "out"], "{}"),
            ("C1", "cap", &["out", "0"], r#"{"c":22e-6}"#),
            ("RL", "res", &["out", "0"], r#"{"r":50}"#),
            ("R1", "res", &["out", "fb"], r#"{"r":73333}"#),
            ("R2", "res", &["fb", "0"], r#"{"r":10000}"#),
        ],
        &[("U1", "async")],
    );
    let w = analysis::tran(&c, 4e-3, 1e-6).unwrap();
    let avg = avg_between(&w, "V(out)", 3.5e-3, 4e-3);
    assert!(close(avg, 5.0, 3e-2), "{avg}");
    // peak current mode: the switch current at turn-off equals the cycle's peak, about the
    // average inductor current (0.1 A x 5 / 3.7) plus half the ripple; never near ilim (4 A)
    let ipk = w.t.iter().zip(wave(&w, "I(L1)")).filter(|(t, _)| **t > 3.5e-3).map(|(_, i)| *i).fold(0.0, f64::max);
    let iavg = avg_between(&w, "I(L1)", 3.5e-3, 4e-3);
    assert!(iavg > 0.12 && iavg < 0.16 && ipk > iavg && ipk < 0.6, "{iavg} {ipk}");
}

#[test]
fn boost_switch_opens_at_the_current_limit() {
    // the output held 10 % low at a duty near 0.55: the peak was 5.44 A for a limit of 6.6 A
    let c = net_var(
        &[
            ("V1", "vdc", &["vin", "0"], r#"{"v":5}"#),
            ("L1", "ind", &["vin", "sw"], r#"{"l":2.6e-6}"#),
            ("U1", "boostic", &["sw", "0", "fb", "vin", "vin"], r#"{"fsw":577e3,"ilim":6.6,"ron":0.06,"vref":1.229,"ss_time":1e-4}"#),
            ("D1", "diode", &["sw", "out"], "{}"),
            ("VO", "vdc", &["out", "0"], r#"{"v":10.8}"#),
            ("R1", "res", &["out", "fb"], r#"{"r":87640}"#),
            ("R2", "res", &["fb", "0"], r#"{"r":10000}"#),
        ],
        &[("U1", "async")],
    );
    let w = analysis::tran(&c, 2e-3, 1e-7).unwrap();
    let ipk = w.t.iter().zip(wave(&w, "I(L1)")).filter(|(t, _)| **t > 1.8e-3).map(|(_, i)| *i).fold(0.0, f64::max);
    assert!(close(ipk, 6.6, 3e-2), "{ipk}");
}

fn tp4056(vbat: f64, rprog: f64) -> OpResult {
    let (sb, sr) = (format!(r#"{{"v":{vbat}}}"#), format!(r#"{{"r":{rprog}}}"#));
    op_of(
        &[
            ("V1", "vdc", &["vcc", "0"], r#"{"v":5}"#),
            ("VB", "vdc", &["bat", "0"], &sb),
            ("RP", "res", &["prog", "0"], &sr),
            ("RC", "res", &["vcc", "chrg"], r#"{"r":10000}"#),
            ("RS", "res", &["vcc", "stdby"], r#"{"r":10000}"#),
            ("U1", "charger", &["0", "prog", "0", "vcc", "bat", "stdby", "chrg", "vcc"], "{}"),
        ],
        &[("U1", "tp4056")],
    )
}

#[test]
fn charger_cc_trickle_status() {
    // 1.2 k on PROG -> 1 A constant current into a 3.7 V cell
    let op = tp4056(3.7, 1200.0);
    let k = op.part_ids.iter().position(|p| p == "U1").unwrap();
    let ib = -op.pin_i[k][4];
    assert!(close(ib, 1.0, 2e-2), "{ib}");
    // CHRG low while charging, STDBY released
    assert!(v(&op, "chrg") < 0.1 && v(&op, "stdby") > 4.9);
    // trickle below 2.9 V: 0.1 Ichg
    let op = tp4056(2.5, 1200.0);
    let ib = -op.pin_i[k][4];
    assert!(close(ib, 0.1, 3e-2), "{ib}");
    // 2.4 k -> 0.5 A
    let op = tp4056(3.7, 2400.0);
    assert!(close(-op.pin_i[k][4], 0.5, 2e-2));
}

#[test]
fn batprot_overdischarge_cuts_od() {
    let c = net(&[
        ("V1", "vpwl", &["vcc", "0"], r#"{"points":[[0,3.7],[0.01,3.7],[0.011,2.2]]}"#),
        ("U1", "batprot", &["od", "0", "oc", "", "vcc", "0"], "{}"),
        ("R1", "res", &["od", "0"], r#"{"r":1e6}"#),
        ("R2", "res", &["oc", "0"], r#"{"r":1e6}"#),
    ]);
    let w = analysis::tran(&c, 0.08, 1e-4).unwrap();
    assert!(wave_at(&w, "V(od)", 0.009) > 3.6);
    // t_od = 40 ms after the drop
    assert!(wave_at(&w, "V(od)", 0.04) > 2.0, "{}", wave_at(&w, "V(od)", 0.04));
    assert!(wave_at(&w, "V(od)", 0.06) < 0.1, "{}", wave_at(&w, "V(od)", 0.06));
    assert!(wave_at(&w, "V(oc)", 0.06) > 2.0);
}

#[test]
fn psu_module_dcdc_power_balance() {
    let op = op_of(&[("V1", "vdc", &["vin", "0"], r#"{"v":12}"#), ("U1", "psu_module", &["vin", "0", "vout", ""], "{}"), ("RL", "res", &["vout", "0"], r#"{"r":10}"#)], &[("U1", "dcdc")]);
    let vo = v(&op, "vout");
    assert!(close(vo, 5.0 * 10.0 / 10.05, 1e-3), "{vo}");
    let k = op.part_ids.iter().position(|p| p == "U1").unwrap();
    let iin = op.pin_i[k][0];
    assert!(close(iin, vo * vo / 10.0 / (0.75 * 12.0), 2e-2), "{iin}");
}

/// A module starting into a 100 uF output capacitor (HLK-PM01 3 W, 5 V, 10 ohm load: 2.5 W) is within its rating: the
/// datasheet's slow start and over-current protection (150 to 200 % of the rated current) carry the charge. The model had
/// neither, charged the capacitor at 33 A through rout and warned of 111 W (W_RATING) in Simulate and live; it also judged
/// a module that just switched on with its new state against the old solution (3.4 W from a 2.5 W resistive load). Now the
/// output sources at most 1.5 times its rated current and the rating is judged on the output power averaged over 20 ms:
/// a sustained overload (5 ohm, 5 W asked) still warns.
#[test]
fn psu_module_start_up_is_within_its_rating() {
    let run = |c_out: Option<f64>, r: f64| {
        let rs = format!(r#"{{"r":{r}}}"#);
        let cs = c_out.map(|c| format!(r#"{{"c":{c}}}"#)).unwrap_or_default();
        let mut parts: Vec<P> = vec![
            ("V1", "vdc", &["vin", "0"], r#"{"v":5}"#),
            ("U1", "psu_module", &["vin", "0", "vout", ""], r#"{"vout":5,"pout":3}"#),
            ("RL", "res", &["vout", "0"], &rs),
        ];
        if c_out.is_some() {
            parts.push(("CO", "cap", &["vout", "0"], &cs));
        }
        let mut c = net_var(&parts, &[("U1", "dcdc")]);
        c.file.sim.extra.insert("start".into(), "rest".into());
        let w = analysis::tran(&c, 0.1, 1e-5).unwrap_or_else(|d| panic!("{d:#?}"));
        let rated = w.diags.iter().any(|d| d.code == "W_RATING");
        let mut l = Live::new(&c).unwrap();
        let mut live_rated = false;
        let mut t = 0.0;
        while t < 0.1 {
            let r = l.advance(1e-3, 1e9);
            t = r.t;
            live_rated |= r.diags.iter().any(|d| d.code == "W_RATING");
        }
        let io = wave_at(&w, "I(RL)", 0.1);
        (rated, live_rated, io, wave(&w, "I(U1.VOUT)").iter().cloned().fold(0.0, |m: f64, x| m.max(x.abs())))
    };
    for (c, r) in [(Some(100e-6), 10.0), (None, 10.0), (None, 8.33)] {
        let (sim, live, _, ipk) = run(c, r);
        assert!(!sim && !live, "C {c:?}, R {r}: W_RATING (Simulate {sim}, live {live})");
        assert!(ipk <= 1.5 * 3.0 / 5.0 + 1e-6, "C {c:?}, R {r}: output current {ipk} A above the OCP");
    }
    let (sim, live, io, _) = run(None, 5.0);
    assert!(sim && live, "a 5 W load on a 3 W module warns (Simulate {sim}, live {live})");
    assert!(close(io, 0.9, 1e-3), "held at the OCP: {io} A");
}

#[test]
fn hbridge_truth_table() {
    for (a1, a2, want) in [(3.3, 0.0, 1.0), (0.0, 3.3, -1.0), (3.3, 3.3, 0.0), (0.0, 0.0, 0.0)] {
        let (s1, s2) = (format!(r#"{{"v":{a1}}}"#), format!(r#"{{"v":{a2}}}"#));
        let op = op_of(
            &[
                ("VM", "vdc", &["vm", "0"], r#"{"v":10}"#),
                ("V1", "vdc", &["ain1", "0"], &s1),
                ("V2", "vdc", &["ain2", "0"], &s2),
                ("U1", "hbridge2", &["ain1", "ain2", "0", "0", "o1", "o2", "", "", "vm", "0", "vm"], "{}"),
                ("RL", "res", &["o1", "o2"], r#"{"r":10}"#),
            ],
            &[("U1", "in_in")],
        );
        let i = (v(&op, "o1") - v(&op, "o2")) / 10.0;
        assert!(close(i, want * 10.0 / 10.36, 2e-2) || (want == 0.0 && i.abs() < 1e-3), "{a1} {a2}: {i}");
    }
}

#[test]
fn stepdrv_full_steps() {
    // full step mode (MS = 000), 1 A limit, STEP pulses with DIR high
    let c = net_var(
        &[
            ("VM", "vdc", &["vm", "0"], r#"{"v":12}"#),
            ("VD", "vdc", &["vdd", "0"], r#"{"v":3.3}"#),
            ("VS", "vpulse", &["step", "0"], r#"{"v1":0,"v2":3.3,"delay":1e-3,"rise":1e-7,"fall":1e-7,"width":1e-4,"period":2e-3}"#),
            ("U1", "stepdrv", &["0", "0", "0", "0", "vdd", "vdd", "step", "vdd", "vm", "0", "a1", "b1", "a2", "b2", "vdd", ""], "{}"),
            ("L1", "ind", &["a1", "m1"], r#"{"l":3e-3}"#),
            ("R1", "res", &["m1", "b1"], r#"{"r":2.8}"#),
            ("L2", "ind", &["a2", "m2"], r#"{"l":3e-3}"#),
            ("R2", "res", &["m2", "b2"], r#"{"r":2.8}"#),
        ],
        &[("U1", "a4988")],
    );
    let w = analysis::tran(&c, 2.9e-3, 1e-5).unwrap();
    let ia = |t: f64| wave_at(&w, "I(L1)", t);
    let ib = |t: f64| wave_at(&w, "I(L2)", t);
    let r = std::f64::consts::FRAC_1_SQRT_2;
    // home 45 deg: both +0.707 A; after one step: 135 deg: A -0.707, B +0.707
    assert!(close(ia(0.9e-3), r, 1e-2) && close(ib(0.9e-3), r, 1e-2), "{} {}", ia(0.9e-3), ib(0.9e-3));
    assert!(close(ia(2.8e-3), -r, 2e-2) && close(ib(2.8e-3), r, 2e-2), "{} {}", ia(2.8e-3), ib(2.8e-3));
}

/// Half-step mode (MS1 = 1, MS2 = MS3 = 0): each STEP edge moves the electrical angle 45 degrees, so the two
/// phase currents pass through the eight states of a two-phase motor, starting from the full-step home state at
/// 45 degrees: (0.707, 0.707), (0, 1), (-0.707, 0.707), (-1, 0), (-0.707, -0.707), (0, -1), (0.707, -0.707),
/// (1, 0). DIR low runs the same cycle the other way. The currents are the target `ilim cos` and `ilim sin`
/// (the lock at a half step is what tells half-step mode from full step, which gives 90 degrees per edge).
#[test]
fn stepdrv_half_steps() {
    const N: usize = 8;
    // electrical angle after `k` steps from the 45 deg home state, DIR high (+) or low (-)
    let want = |k: usize, dir_up: bool| {
        let th = std::f64::consts::PI / 4.0 + if dir_up { 1.0 } else { -1.0 } * k as f64 * std::f64::consts::PI / 4.0;
        (th.cos(), th.sin())
    };
    for dir_up in [true, false] {
        let c = net_var(
            &[
                ("VM", "vdc", &["vm", "0"], r#"{"v":12}"#),
                ("VD", "vdc", &["vdd", "0"], r#"{"v":3.3}"#),
                ("VS", "vpulse", &["step", "0"], r#"{"v1":0,"v2":3.3,"delay":1e-3,"rise":1e-7,"fall":1e-7,"width":1e-4,"period":2e-3}"#),
                ("U1", "stepdrv", &["0", "vdd", "0", "0", "vdd", "vdd", "step", if dir_up { "vdd" } else { "0" }, "vm", "0", "a1", "b1", "a2", "b2", "vdd", ""], "{}"),
                ("L1", "ind", &["a1", "m1"], r#"{"l":3e-3}"#),
                ("R1", "res", &["m1", "b1"], r#"{"r":2.8}"#),
                ("L2", "ind", &["a2", "m2"], r#"{"l":3e-3}"#),
                ("R2", "res", &["m2", "b2"], r#"{"r":2.8}"#),
            ],
            &[("U1", "a4988")],
        );
        // the home state runs up to the first STEP rise at 1 ms, state k from the edge before it to the next;
        // sample 0.3 ms before the next rising edge
        let w = analysis::tran(&c, 1.0e-3 + N as f64 * 2e-3, 5e-6).unwrap();
        let ia = |t: f64| wave_at(&w, "I(L1)", t);
        let ib = |t: f64| wave_at(&w, "I(L2)", t);
        for k in 0..N {
            let t = 1.0e-3 + 2.0e-3 * k as f64 - 0.3e-3;
            let (ca, cb) = want(k, dir_up);
            assert!(close(ia(t), ca, 1e-2), "DIR {} state {k}: I(L1) {} A, want {ca}", if dir_up { "high" } else { "low" }, ia(t));
            assert!(close(ib(t), cb, 1e-2), "DIR {} state {k}: I(L2) {} A, want {cb}", if dir_up { "high" } else { "low" }, ib(t));
        }
    }
}

#[test]
fn offline_switch_current_and_feedback() {
    // FB below vfb: the switch passes ilim / 2 (averaged) from D to S into the load; above: off
    for (fb, want) in [(0.0, 0.125), (3.0, 0.0)] {
        let sf = format!(r#"{{"v":{fb}}}"#);
        let op = op_of(
            &[
                ("VD", "vdc", &["d", "0"], r#"{"v":100}"#),
                ("RL", "res", &["s", "0"], r#"{"r":100}"#),
                ("VF", "vdc", &["fb", "s"], &sf),
                ("CB", "res", &["bp", "s"], r#"{"r":1e6}"#),
                ("U1", "offline", &["d", "s", "fb", "bp"], "{}"),
            ],
            &[("U1", "buck")],
        );
        let i = v(&op, "s") / 100.0;
        assert!((i - want).abs() < 2e-3, "fb {fb}: {i}");
        // BP regulated at 5.85 V from the drain
        assert!(close(v(&op, "bp") - v(&op, "s"), 5.85, 1e-2), "{}", v(&op, "bp") - v(&op, "s"));
    }
}

/// Chopper form (`ripple` = 1): each phase is driven with +-VMOT until its current reaches the
/// target, then slow decay for toff: the winding current saw-tooths just below the target.
#[test]
fn stepdrv_chopper_ripple() {
    let c = net_var(
        &[
            ("VM", "vdc", &["vm", "0"], r#"{"v":12}"#),
            ("VD", "vdc", &["vdd", "0"], r#"{"v":3.3}"#),
            ("VS", "vpulse", &["step", "0"], r#"{"v1":0,"v2":3.3,"delay":1e-3,"rise":1e-7,"fall":1e-7,"width":1e-4,"period":2e-3}"#),
            ("U1", "stepdrv", &["0", "0", "0", "0", "vdd", "vdd", "step", "vdd", "vm", "0", "a1", "b1", "a2", "b2", "vdd", ""], r#"{"ripple":1}"#),
            ("L1", "ind", &["a1", "m1"], r#"{"l":3e-3}"#),
            ("R1", "res", &["m1", "b1"], r#"{"r":2.8}"#),
            ("L2", "ind", &["a2", "m2"], r#"{"l":3e-3}"#),
            ("R2", "res", &["m2", "b2"], r#"{"r":2.8}"#),
        ],
        &[("U1", "a4988")],
    );
    let w = analysis::tran(&c, 2.9e-3, 1e-5).unwrap();
    let r = std::f64::consts::FRAC_1_SQRT_2;
    let win = |name: &str, t0: f64, t1: f64| {
        let s: Vec<f64> = w.t.iter().zip(wave(&w, name)).filter(|(t, _)| **t > t0 && **t < t1).map(|(_, i)| *i).collect();
        (s.iter().cloned().fold(f64::MAX, f64::min), s.iter().cloned().fold(f64::MIN, f64::max))
    };
    let (lo, hi) = win("I(L1)", 0.6e-3, 0.95e-3);
    assert!(hi < r * 1.03 && hi > r * 0.97 && lo < hi - 0.005 && lo > r * 0.8, "A {lo}..{hi}");
    // after the step: phase A reversed
    let (lo, hi) = win("I(L1)", 2.4e-3, 2.85e-3);
    assert!(lo > -r * 1.03 && lo < -r * 0.97 && hi < -r * 0.8, "A' {lo}..{hi}");
    let (lo, hi) = win("I(L2)", 2.4e-3, 2.85e-3);
    assert!(hi < r * 1.03 && lo > r * 0.8, "B {lo}..{hi}");
}

/// audit-ext EXT-05: an MCP73831 with no battery (only a resistor on VBAT) used to stop the transient at t = 0
/// (termination and recharge toggled at one time point); with the 1 ms deglitch it runs and STAT flickers.
#[test]
fn charger_without_battery_runs() {
    let c = net_var(
        &[
            ("V1", "vdc", &["vdd", "0"], r#"{"v":5}"#),
            ("U1", "charger", &["stat", "0", "bat", "vdd", "prog"], "{}"),
            ("RP", "res", &["prog", "0"], r#"{"r":10e3}"#),
            ("RB", "res", &["bat", "0"], r#"{"r":10e3}"#),
            ("RS", "res", &["vdd", "stat"], r#"{"r":10e3}"#),
        ],
        &[("U1", "mcp73831")],
    );
    let op = analysis::op(&c).unwrap();
    assert!(!op.diags.iter().any(|d| d.code == "W_DC_CYCLE"), "{:?}", op.diags);
    let w = analysis::tran(&c, 10e-3, 1e-5).unwrap_or_else(|d| panic!("{d:#?}"));
    // the state flips no faster than the deglitch time
    let s = w.series.iter().find(|s| s.name == "V(stat)").unwrap();
    let mut flips = 0;
    for k in 1..s.values.len() {
        if (s.values[k] > 2.5) != (s.values[k - 1] > 2.5) {
            flips += 1;
        }
    }
    assert!(flips >= 2 && flips <= 12, "{flips}");
}

/// A transient that starts from rest (`C1` has `ic`, and the live view's `start: rest` uses the same start) solves
/// no operating point: every node is at 0 V at t = 0. The all-zero point is not a settled undervoltage, so the
/// DW01A's overdischarge fault must not latch there: its delay t_od (40 ms) has not run. VCC comes up here through
/// a 10 k / 1 uF filter: VCC crosses v_od = 2.4 V at 10.1 ms, so OD (high on a healthy cell) stays high.
#[test]
fn batprot_starts_without_an_overdischarge_fault_at_rest_with_uic() {
    let c = net(&[
        ("V1", "vdc", &["src", "0"], r#"{"v":3.7}"#),
        ("R1", "res", &["src", "vcc"], r#"{"r":10000}"#),
        ("C1", "cap", &["vcc", "0"], r#"{"c":1e-6,"ic":0}"#),
        ("U1", "batprot", &["od", "0", "oc", "", "vcc", "0"], "{}"),
        ("ROD", "res", &["od", "0"], r#"{"r":1e6}"#),
        ("ROC", "res", &["oc", "0"], r#"{"r":1e6}"#),
    ]);
    let w = analysis::tran(&c, 0.02, 2e-5).unwrap_or_else(|d| panic!("{d:#?}"));
    // VCC = 3.7 (1 - e^-t/10 ms): 1.45 V at 5 ms, 2.03 V at 8 ms, 3.20 V at 20 ms.
    for t in [5e-3, 8e-3] {
        let vcc = wave_at(&w, "V(vcc)", t);
        assert!(vcc > 1.3 && vcc < 2.2, "V(vcc) at {t}: {vcc}");
        let od = wave_at(&w, "V(od)", t);
        assert!(close(od, vcc, 2e-2), "V(od) at {t} s: {od} with V(vcc) = {vcc}: the all-zero uic point latched the overdischarge fault");
    }
    // once the cell is up, OD is high at VCC; OC never dropped
    let vcc = wave_at(&w, "V(vcc)", 20e-3);
    assert!(close(vcc, 3.2, 5e-2), "{vcc}");
    assert!(close(wave_at(&w, "V(od)", 20e-3), vcc, 2e-2), "{}", wave_at(&w, "V(od)", 20e-3));
    assert!(close(wave_at(&w, "V(oc)", 20e-3), vcc, 2e-2), "{}", wave_at(&w, "V(oc)", 20e-3));
}

// ---------------------------------------------------------------------------------------------------------------
// The rest of the stateful parts of ext/power2.rs at a start from rest. Each must start from its rest state, not
// from a settled state read at the all-zero uic point; these checks pass on the base code and stay green.

/// Charger (TP4056) from rest: at the all-zero point VCC = 0 -> Off (no charge state is read there); with VCC = 5 V
/// at the first transient point the 3.7 V cell starts CC charging (state 1), CHRG low, STDBY released.
#[test]
fn charger_starts_charging_at_a_uic_start() {
    let c = net_var(
        &[
            ("V1", "vdc", &["vcc", "0"], r#"{"v":5}"#),
            ("VB", "vdc", &["bat", "0"], r#"{"v":3.7}"#),
            ("RP", "res", &["prog", "0"], r#"{"r":1200}"#),
            ("RC", "res", &["vcc", "chrg"], r#"{"r":10000}"#),
            ("RS", "res", &["vcc", "stdby"], r#"{"r":10000}"#),
            ("C1", "cap", &["vcc", "0"], r#"{"c":1e-6,"ic":0}"#),
            ("U1", "charger", &["0", "prog", "0", "vcc", "bat", "stdby", "chrg", "vcc"], "{}"),
        ],
        &[("U1", "tp4056")],
    );
    let w = analysis::tran(&c, 5e-3, 1e-5).unwrap_or_else(|d| panic!("{d:#?}"));
    assert_eq!(wave_at(&w, "@U1[state]", 1e-3), 1.0, "state at 1 ms");
    assert_eq!(wave_at(&w, "@U1[state]", 4e-3), 1.0, "state at 4 ms");
    assert!(wave_at(&w, "V(chrg)", 2e-3) < 0.2, "V(chrg) at 2 ms: {}", wave_at(&w, "V(chrg)", 2e-3));
    assert!(wave_at(&w, "V(stdby)", 2e-3) > 4.9, "V(stdby) at 2 ms: {}", wave_at(&w, "V(stdby)", 2e-3));
}

/// Boost (MT3608-style) with EN tied to VIN from rest: at the all-zero point EN = 0, so the converter is off and
/// its soft start counts from the first transient point. The output starts at 0 (12 mV at 2 us), not at the 5 V
/// operating point, and settles at 5 V.
#[test]
fn boost_starts_from_rest_at_a_uic_start() {
    let c = net_var(
        &[
            ("V1", "vdc", &["vin", "0"], r#"{"v":3.7}"#),
            ("L1", "ind", &["vin", "sw"], r#"{"l":22e-6}"#),
            ("U1", "boostic", &["sw", "0", "fb", "vin", "vin"], r#"{"fsw":500e3,"ss_time":2e-4}"#),
            ("D1", "diode", &["sw", "out"], "{}"),
            ("C1", "cap", &["out", "0"], r#"{"c":22e-6,"ic":0}"#),
            ("RL", "res", &["out", "0"], r#"{"r":50}"#),
            ("R1", "res", &["out", "fb"], r#"{"r":73333}"#),
            ("R2", "res", &["fb", "0"], r#"{"r":10000}"#),
        ],
        &[("U1", "async")],
    );
    let w = analysis::tran(&c, 4e-3, 1e-6).unwrap_or_else(|d| panic!("{d:#?}"));
    let early = wave_at(&w, "V(out)", 2e-6);
    assert!(early < 1.0, "V(out) at 2 us: {early}: the boost started at its operating point");
    let avg = avg_between(&w, "V(out)", 3.5e-3, 4e-3);
    assert!(close(avg, 5.0, 3e-2), "V(out) 3.5-4 ms: {avg}");
}

/// psu_module (dcdc) from rest with VIN = 12 V and a 1 uF output capacitor (ic 0): at the all-zero point VIN = 0 so
/// the module is not ok and sources no power; the first transient point enables it, the output comes up at 4.975 V
/// (5 V behind 0.05 ohm into 10 ohm) and no rating warning is raised.
#[test]
fn psu_module_starts_from_rest_at_a_uic_start() {
    let c = net(&[
        ("V1", "vdc", &["vin", "0"], r#"{"v":12}"#),
        ("U1", "psu_module", &["vin", "0", "vout", ""], "{}"),
        ("CO", "cap", &["vout", "0"], r#"{"c":1e-6,"ic":0}"#),
        ("RL", "res", &["vout", "0"], r#"{"r":10}"#),
    ]);
    let w = analysis::tran(&c, 5e-3, 1e-5).unwrap_or_else(|d| panic!("{d:#?}"));
    for t in [0.2e-3, 4e-3] {
        let vo = wave_at(&w, "V(vout)", t);
        assert!(close(vo, 4.975, 2e-2), "V(vout) at {t}: {vo}");
    }
    assert!(!w.diags.iter().any(|d| d.code == "W_RATING"), "{:?}", w.diags);
}

/// hbridge2 (in_in) from rest: at the all-zero point the inputs are 0, so every switch is open; the first transient
/// point sees AIN1 high (nSLEEP = VM) and drives AOUT1 = VM, AOUT2 = GND (4.913 V and 0.087 V into 10 ohm).
#[test]
fn hbridge2_starts_from_rest_at_a_uic_start() {
    let c = net_var(
        &[
            ("VM", "vdc", &["vm", "0"], r#"{"v":5}"#),
            ("V1", "vdc", &["ain1", "0"], r#"{"v":3.3}"#),
            ("C1", "cap", &["vm", "0"], r#"{"c":1e-6,"ic":0}"#),
            ("U1", "hbridge2", &["ain1", "0", "0", "0", "o1", "o2", "", "", "vm", "0", "vm"], "{}"),
            ("RL", "res", &["o1", "o2"], r#"{"r":10}"#),
        ],
        &[("U1", "in_in")],
    );
    let w = analysis::tran(&c, 2e-3, 1e-5).unwrap_or_else(|d| panic!("{d:#?}"));
    assert!(close(wave_at(&w, "V(o1)", 1e-3), 4.913, 2e-2), "{}", wave_at(&w, "V(o1)", 1e-3));
    assert!(wave_at(&w, "V(o2)", 1e-3) < 0.2, "{}", wave_at(&w, "V(o2)", 1e-3));
    assert!(close(wave_at(&w, "I(RL)", 1e-3), 0.4826, 2e-2), "{}", wave_at(&w, "I(RL)", 1e-3));
}

/// stepdrv (A4988) from rest, enabled (EN low, SLP and RST high), no STEP: at the all-zero point the control pins
/// read 0 (disabled) so no winding current flows; the first transient point enables the driver and the home
/// (45 degree) phase currents 0.707 A appear. The all-zero point sets the target currents in `targets`, but with
/// `pv.en` 0 they drive nothing.
#[test]
fn stepdrv_starts_from_rest_at_a_uic_start() {
    let c = net_var(
        &[
            ("VM", "vdc", &["vm", "0"], r#"{"v":12}"#),
            ("VD", "vdc", &["vdd", "0"], r#"{"v":3.3}"#),
            ("C1", "cap", &["vm", "0"], r#"{"c":1e-6,"ic":0}"#),
            ("U1", "stepdrv", &["0", "0", "0", "0", "vdd", "vdd", "0", "vdd", "vm", "0", "a1", "b1", "a2", "b2", "vdd", ""], "{}"),
            ("L1", "ind", &["a1", "m1"], r#"{"l":3e-3}"#),
            ("R1", "res", &["m1", "b1"], r#"{"r":2.8}"#),
            ("L2", "ind", &["a2", "m2"], r#"{"l":3e-3}"#),
            ("R2", "res", &["m2", "b2"], r#"{"r":2.8}"#),
        ],
        &[("U1", "a4988")],
    );
    let w = analysis::tran(&c, 2e-3, 1e-5).unwrap_or_else(|d| panic!("{d:#?}"));
    let r = std::f64::consts::FRAC_1_SQRT_2;
    assert!(close(wave_at(&w, "I(L1)", 1e-3), r, 1e-2), "{}", wave_at(&w, "I(L1)", 1e-3));
    assert!(close(wave_at(&w, "I(L2)", 1e-3), r, 1e-2), "{}", wave_at(&w, "I(L2)", 1e-3));
}

/// offline (buck) from rest: the control integrator is an internal capacitor with no ic, so it starts uncharged
/// (0 V), as ngspice's capacitor without ic; the BP supply ramps from 0 through its 1 k (3.70 V at 1 ms) and the
/// switch passes the current limit 0.125 A into 100 ohm (V(s) = 12.72 V).
#[test]
fn offline_starts_from_rest_at_a_uic_start() {
    let c = net_var(
        &[
            ("VD", "vdc", &["d", "0"], r#"{"v":100}"#),
            ("RL", "res", &["s", "0"], r#"{"r":100}"#),
            ("VF", "vdc", &["fb", "s"], r#"{"v":0}"#),
            ("CB", "res", &["bp", "s"], r#"{"r":1e6}"#),
            ("C1", "cap", &["bp", "s"], r#"{"c":1e-6,"ic":0}"#),
            ("U1", "offline", &["d", "s", "fb", "bp"], "{}"),
        ],
        &[("U1", "buck")],
    );
    let w = analysis::tran(&c, 5e-3, 1e-5).unwrap_or_else(|d| panic!("{d:#?}"));
    assert!(close(wave_at(&w, "@U1[i_sw]", 1e-3), 0.125, 2e-2), "{}", wave_at(&w, "@U1[i_sw]", 1e-3));
    let vs = wave_at(&w, "V(s)", 1e-3);
    assert!(close(vs, 12.715, 2e-2), "{vs}");
    let bp = wave_at(&w, "V(bp)", 1e-3) - vs;
    assert!(close(bp, 3.696, 3e-2), "{bp}");
    let bp5 = wave_at(&w, "V(bp)", 5e-3) - wave_at(&w, "V(s)", 5e-3);
    assert!(bp5 > 5.6 && bp5 < 5.9, "{bp5}");
}
