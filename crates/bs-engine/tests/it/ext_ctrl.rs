//! Controller and driver ICs (DEVICES.md): gatedrv, hbridge, supervisor,
//! pwmctl (closed loops), ledctl, chgctl.
use crate::common;
use bs_engine::analysis;
use bs_engine::*;
use common::*;

type P<'a> = (&'a str, &'a str, &'a [&'a str], &'a str);

fn tran(parts: &[P], var: &[(&str, &str)], stop: f64, dt: f64) -> Waves {
    analysis::tran(&net_var(parts, var), stop, dt).unwrap_or_else(|d| panic!("{d:#?}"))
}
fn op_v(parts: &[P], var: &[(&str, &str)]) -> OpResult {
    analysis::op(&net_var(parts, var)).unwrap_or_else(|d| panic!("{d:#?}"))
}

#[test]
fn gatedrv_half_bridge_bootstrap_and_uvlo() {
    // UCC27282-style: HIN / LIN 100 kHz complementary, HS held low by the low-side load,
    // 100 nF bootstrap charged through the internal diode, 2.2 nF on each gate
    let parts: Vec<P> = vec![
        ("VD", "vdc", &["vdd", "0"], r#"{"v":12}"#),
        ("VH", "vpulse", &["hin", "0"], r#"{"v1":0,"v2":3.3,"delay":2e-6,"rise":1e-8,"fall":1e-8,"width":4e-6,"period":1e-5}"#),
        ("VL", "vpulse", &["lin", "0"], r#"{"v1":3.3,"v2":0,"delay":2e-6,"rise":1e-8,"fall":1e-8,"width":4e-6,"period":1e-5}"#),
        ("U1", "gatedrv", &["hin", "lin", "vdd", "0", "ho", "hs", "lo", "vb"], "{}"),
        ("CB", "cap", &["vb", "hs"], r#"{"c":1e-7}"#),
        ("RHS", "res", &["hs", "0"], r#"{"r":100}"#),
        ("CH", "cap", &["ho", "hs"], r#"{"c":2.2e-9}"#),
        ("CL", "cap", &["lo", "0"], r#"{"c":2.2e-9}"#),
    ];
    let w = tran(&parts, &[("U1", "half_bridge")], 40e-6, 2e-8);
    // at the op LIN is high: LO at VDD, bootstrap charged to VDD minus the diode
    let vboot = wave_at(&w, "V(vb)", 1e-6) - wave_at(&w, "V(hs)", 1e-6);
    assert!(vboot > 10.8 && vboot < 11.6, "boot {vboot}");
    assert!(wave_at(&w, "V(lo)", 1e-6) > 11.9);
    // HIN high (t = 2..6 us + period): HO - HS ~ VB - HS, LO low (propagation 20 ns + edge)
    let ho = wave_at(&w, "V(ho)", 15e-6) - wave_at(&w, "V(hs)", 15e-6);
    assert!(ho > 10.5, "ho {ho}");
    assert!(wave_at(&w, "V(lo)", 15e-6) < 0.1);
    assert!(wave_at(&w, "V(ho)", 19e-6) - wave_at(&w, "V(hs)", 19e-6) < 0.1);
    // the edges: 2.2 nF behind 5 ohm source -> 10-90 % in about 2.2 tau = 24 ns, after tpd 20 ns
    let up = rising_crossings(&w, "V(lo)", 6.0);
    let t50 = up.iter().find(|&&t| t > 15e-6).copied().unwrap();
    assert!(t50 > 16e-6 + 20e-9 && t50 < 16e-6 + 80e-9, "{t50}");
    // UVLO: VDD 3 V keeps both outputs low
    let mut low = parts.clone();
    low[0] = ("VD", "vdc", &["vdd", "0"], r#"{"v":3}"#);
    let w = tran(&low, &[("U1", "half_bridge")], 20e-6, 2e-8);
    assert!(wave(&w, "V(lo)").iter().all(|v| v.abs() < 0.05));
    assert!(w.t.iter().zip(wave(&w, "V(ho)")).all(|(_, v)| *v < 3.5));
}

#[test]
fn gatedrv_least_dead_time_runs_from_the_other_outputs_turn_off() {
    // UCC27712: 100 ns to turn on, 70 ns to turn off, 150 ns between the outputs, interlocked inputs
    let edges = |hin: &str, lin: &str, p: &str| -> Waves {
        let parts: Vec<P> = vec![
            ("VD", "vdc", &["vdd", "0"], r#"{"v":15}"#),
            ("VB", "vdc", &["vb", "0"], r#"{"v":15}"#),
            ("VH", "vpulse", &["hin", "0"], hin),
            ("VL", "vpulse", &["lin", "0"], lin),
            ("U1", "gatedrv", &["hin", "lin", "vdd", "0", "ho", "0", "lo", "vb"], p),
            ("RH", "res", &["ho", "0"], r#"{"r":10000}"#),
            ("RL", "res", &["lo", "0"], r#"{"r":10000}"#),
        ];
        tran(&parts, &[("U1", "half_bridge")], 4e-6, 5e-9)
    };
    let p = r#"{"tpd":1e-7,"tpd_off":7e-8,"dt_min":1.5e-7,"interlock":1}"#;
    let up = r#"{"v1":0,"v2":5,"delay":1e-6,"rise":1e-10,"fall":1e-10,"width":1e-6,"period":1}"#;
    let down = r#"{"v1":5,"v2":0,"delay":1e-6,"rise":1e-10,"fall":1e-10,"width":1e-6,"period":1}"#;
    let falling_crossings = |w: &Waves, name: &str, level: f64| -> Vec<f64> {
        let s = wave(w, name);
        (1..s.len()).filter(|&k| s[k - 1] > level && s[k] <= level).map(|k| w.t[k - 1] + (s[k - 1] - level) / (s[k - 1] - s[k]) * (w.t[k] - w.t[k - 1])).collect()
    };
    let near = |got: f64, want: f64| assert!((got - want).abs() < 2e-9, "{got} against {want}");
    // the other output is long off: the plain delays
    let w = edges(up, r#"{"v1":0,"v2":0}"#, p);
    near(rising_crossings(&w, "V(ho)", 7.5)[0] - 2.5e-9, 1.1e-6);
    near(falling_crossings(&w, "V(ho)", 7.5)[0] - 2.5e-9, 2.07e-6);
    // complementary inputs: 150 ns after the other output is off
    let w = edges(up, down, p);
    near(falling_crossings(&w, "V(lo)", 7.5)[0] - 2.5e-9, 1.07e-6);
    near(rising_crossings(&w, "V(ho)", 7.5)[0] - 2.5e-9, 1.22e-6);
    near(rising_crossings(&w, "V(lo)", 7.5)[0] - 2.5e-9, 2.22e-6);
    // without the two options one delay holds for both edges
    let w = edges(up, down, r#"{"tpd":1e-7}"#);
    near(rising_crossings(&w, "V(ho)", 7.5)[0] - 2.5e-9, 1.1e-6);
    near(falling_crossings(&w, "V(lo)", 7.5)[0] - 2.5e-9, 1.1e-6);
}

#[test]
fn gatedrv_low_side_switches_a_mosfet() {
    let w = tran(
        &[
            ("VD", "vdc", &["vdd", "0"], r#"{"v":12}"#),
            ("VI", "vpulse", &["in", "0"], r#"{"v1":0,"v2":5,"delay":1e-6,"rise":1e-8,"fall":1e-8,"width":2e-6,"period":5e-6}"#),
            ("U1", "gatedrv", &["in", "vdd", "0", "g"], r#"{"src_a":4,"snk_a":4}"#),
            ("M1", "nmos", &["d", "g", "0", "0"], r#"{"vto":2,"kp":5}"#),
            ("RD", "res", &["vdd", "d"], r#"{"r":12}"#),
        ],
        &[("U1", "low")],
        10e-6,
        2e-8,
    );
    assert!(wave_at(&w, "V(g)", 2e-6) > 11.9 && wave_at(&w, "V(d)", 2e-6) < 0.2, "{}", wave_at(&w, "V(d)", 2e-6));
    assert!(wave_at(&w, "V(g)", 4.5e-6) < 0.05 && wave_at(&w, "V(d)", 4.5e-6) > 11.9);
}

#[test]
fn hbridge_truth_table_and_current_limit() {
    for (var, a, b, want) in [("in1_in2", 3.3, 0.0, 1.0), ("in1_in2", 0.0, 3.3, -1.0), ("in1_in2", 3.3, 3.3, 0.0), ("pwm_dir", 3.3, 3.3, 1.0), ("pwm_dir", 3.3, 0.0, -1.0), ("pwm_dir", 0.0, 3.3, 0.0)] {
        let (sa, sb) = (format!(r#"{{"v":{a}}}"#), format!(r#"{{"v":{b}}}"#));
        let op = op_v(
            &[
                ("VM", "vdc", &["vm", "0"], r#"{"v":12}"#),
                ("V1", "vdc", &["in1", "0"], &sa),
                ("V2", "vdc", &["in2", "0"], &sb),
                ("U1", "hbridge", &["vm", "0", "in1", "in2", "o1", "o2"], r#"{"rds_on":0.5}"#),
                ("RL", "res", &["o1", "o2"], r#"{"r":11}"#),
            ],
            &[("U1", var)],
        );
        let i = (v(&op, "o1") - v(&op, "o2")) / 11.0;
        assert!((i - want * 12.0 / 12.0).abs() < 2e-2, "{var} {a} {b}: {i}");
    }
    // current limit: 1 ohm motor + 1 mH from 12 V would draw 11 A; ilim 2 A chops it
    let w = tran(
        &[
            ("VM", "vdc", &["vm", "0"], r#"{"v":12}"#),
            ("V1", "vpulse", &["in1", "0"], r#"{"v1":0,"v2":3.3,"delay":1e-5,"rise":1e-7,"fall":1e-7,"width":1,"period":2}"#),
            ("U1", "hbridge", &["vm", "0", "in1", "0", "o1", "o2"], r#"{"rds_on":0.1,"ilim":2}"#),
            ("L1", "ind", &["o1", "m"], r#"{"l":1e-3}"#),
            ("R1", "res", &["m", "o2"], r#"{"r":1}"#),
        ],
        &[("U1", "in1_in2")],
        3e-3,
        1e-6,
    );
    let imax = wave(&w, "I(L1)").iter().cloned().fold(0.0, f64::max);
    assert!(imax < 2.3 && imax > 1.8, "{imax}");
}

#[test]
fn supervisor_reset_delay_and_window() {
    let w = tran(
        &[
            ("V1", "vpwl", &["vin", "0"], r#"{"points":[[0,0],[1e-3,3.3],[3e-3,3.3],[4e-3,2.5]]}"#),
            ("U1", "supervisor", &["vin", "0", "out"], r#"{"vth":2.93,"delay":2e-4}"#),
            ("RL", "res", &["out", "0"], r#"{"r":1e5}"#),
        ],
        &[("U1", "reset")],
        5e-3,
        1e-5,
    );
    // rising through 2.96 V at 0.897 ms -> high 0.2 ms later; falling through 2.93 V at 3.46 ms
    let up = rising_crossings(&w, "V(out)", 1.5);
    assert!(up.len() == 1 && (up[0] - (2.96 / 3.3 * 1e-3 + 2e-4)).abs() < 2e-5, "{up:?}");
    assert!(wave_at(&w, "V(out)", 3.4e-3) > 2.9 && wave_at(&w, "V(out)", 3.6e-3) < 0.05);
    // window: out high only between 2.93 and 3.22 V
    for (vin, hi) in [(2.5, false), (3.0, true), (3.5, false)] {
        let s = format!(r#"{{"v":{vin}}}"#);
        let op = op_v(&[("V1", "vdc", &["vin", "0"], &s), ("U1", "supervisor", &["vin", "0", "out"], "{}"), ("RL", "res", &["out", "0"], r#"{"r":1e5}"#)], &[("U1", "window")]);
        assert_eq!(v(&op, "out") > 1.0, hi, "{vin}");
    }
}

/// TL494-style voltage-mode buck 12 V -> 5 V at 1 A, 100 kHz: the error amplifier integrates
/// on 680 nF at COMP, the ramp comparator sets the duty, soft start 1 ms.
#[test]
fn pwmctl_vmode_buck_12_to_5() {
    let w = tran(
        &[
            ("V1", "vdc", &["in", "0"], r#"{"v":12}"#),
            ("U1", "pwmctl", &["in", "0", "fb", "comp", "0", "gate", "", "", ""], r#"{"fsw":1e5,"vref":0.8}"#),
            ("S1", "vswitch", &["in", "sw", "gate", "0"], r#"{"ron":0.05,"roff":1e7,"von":6,"voff":5}"#),
            ("D1", "diode", &["0", "sw"], r#"{"is":1e-8,"n":1.2}"#),
            ("L1", "ind", &["sw", "out"], r#"{"l":47e-6}"#),
            ("C1", "cap", &["out", "0"], r#"{"c":100e-6}"#),
            ("RL", "res", &["out", "0"], r#"{"r":5}"#),
            ("R1", "res", &["out", "fb"], r#"{"r":52500}"#),
            ("R2", "res", &["fb", "0"], r#"{"r":10000}"#),
            ("CC", "cap", &["comp", "0"], r#"{"c":6.8e-7}"#),
        ],
        &[("U1", "vmode")],
        8e-3,
        1e-6,
    );
    let vo = avg_between(&w, "V(out)", 7e-3, 8e-3);
    assert!(close(vo, 5.0, 1e-2), "{vo}");
    // switching at 100 kHz
    let n = rising_crossings(&w, "V(gate)", 6.0).iter().filter(|&&t| t > 7e-3).count();
    assert!((99..=101).contains(&n), "{n} cycles");
    // soft start: no overshoot beyond 10 %
    let vmax = wave(&w, "V(out)").iter().cloned().fold(0.0, f64::max);
    assert!(vmax < 5.5, "{vmax}");
}

fn boost_parts(rload: &'static str) -> Vec<P<'static>> {
    vec![
        ("V1", "vdc", &["in", "0"], r#"{"v":12}"#),
        ("U1", "pwmctl", &["in", "0", "fb", "comp", "cs", "gate", "", "", ""], r#"{"fsw":1e5,"vref":2.5,"uvlo_on":8.4,"uvlo_off":7.6,"slope":3e4,"ss_time":2e-3,"dmax":0.9,"blanking":1.5e-7}"#),
        ("L1", "ind", &["in", "sw"], r#"{"l":22e-6}"#),
        ("M1", "nmos", &["sw", "gate", "cs", "cs"], r#"{"vto":2,"kp":20}"#),
        ("RS", "res", &["cs", "0"], r#"{"r":0.1}"#),
        ("D1", "diode", &["sw", "out"], r#"{"is":1e-8,"n":1.2}"#),
        ("C1", "cap", &["out", "0"], r#"{"c":100e-6}"#),
        ("RL", "res", &["out", "0"], rload),
        ("R1", "res", &["out", "fb"], r#"{"r":86400}"#),
        ("R2", "res", &["fb", "0"], r#"{"r":10000}"#),
        ("RC", "res", &["comp", "cz"], r#"{"r":20000}"#),
        ("CC", "cap", &["cz", "0"], r#"{"c":1e-8}"#),
        ("CP", "cap", &["comp", "0"], r#"{"c":2.2e-10}"#),
    ]
}

/// UC3843-style peak-current-mode boost 12 V -> 24 V at 0.5 A, 100 kHz, slope compensation,
/// leading-edge blanking, cycle-by-cycle limit (CS threshold (COMP - 1.4) / 3, max 1 V).
#[test]
fn pwmctl_cmode_boost_12_to_24() {
    let w = tran(&boost_parts(r#"{"r":48}"#), &[("U1", "cmode")], 10e-3, 1e-6);
    let vo = avg_between(&w, "V(out)", 9e-3, 10e-3);
    assert!(close(vo, 24.0, 1e-2), "{vo}");
    let n = rising_crossings(&w, "V(gate)", 6.0).iter().filter(|&&t| t > 9e-3).count();
    assert!((99..=101).contains(&n), "{n} cycles");
    // inductor: 1.04 A average (0.5 A x 24 / 12 / efficiency), 2.7 A p-p ripple (12 V x 5 us / 22 uH)
    let ipk = w.t.iter().zip(wave(&w, "I(L1)")).filter(|(t, _)| **t > 9e-3).map(|(_, i)| *i).fold(0.0, f64::max);
    assert!(ipk > 2.1 && ipk < 2.7, "{ipk}");
    // the peak sits on the CS threshold: (COMP - 1.4) / 3 minus the slope ramp at turn-off
    let comp = avg_between(&w, "V(comp)", 9e-3, 10e-3);
    assert!(comp > 2.0 && comp < 3.0, "{comp}");
    // cycle-by-cycle limit: a 6 ohm load asks for 8 A; CS clamps the peak at 1 V / 0.1 ohm
    let w = tran(&boost_parts(r#"{"r":6}"#), &[("U1", "cmode")], 4e-3, 1e-6);
    let ipk = wave(&w, "I(L1)").iter().cloned().fold(0.0, f64::max);
    assert!(ipk < 10.0 * 1.05 && ipk > 8.0, "{ipk}");
    assert!(avg_between(&w, "V(out)", 3.5e-3, 4e-3) < 23.0);
}

/// L6562-style transition-mode PFC boost from 120 Vrms / 50 Hz into a 400 V bus: constant
/// on-time (COMP held at 1.5 V -> 5 us), the next cycle starts at the inductor current zero
/// crossing (shunt -> ZCD on RT). The line current then follows the line voltage:
/// average I(L) = Vin(t) ton / (2 L).
#[test]
fn pwmctl_pfc_input_current_follows_the_sine() {
    let w = tran(
        &[
            ("V1", "vsin", &["ac", "ac2"], r#"{"amp":170,"freq":50}"#),
            ("RF", "res", &["ac2", "0"], r#"{"r":1e6}"#),
            ("B1", "bridge", &["ac", "ac2", "rect", "ret"], "{}"),
            ("RSH", "res", &["ret", "0"], r#"{"r":0.1}"#),
            ("E1", "vcvs", &["zcd", "0", "0", "ret"], r#"{"gain":10}"#),
            ("VCC", "vdc", &["vcc", "0"], r#"{"v":15}"#),
            ("VC", "vdc", &["comp", "0"], r#"{"v":1.5}"#),
            ("U1", "pwmctl", &["vcc", "0", "0", "comp", "0", "gate", "", "", "zcd"], r#"{"ton":1e-5,"ss_time":0}"#),
            ("L1", "ind", &["rect", "sw"], r#"{"l":5e-4}"#),
            ("M1", "nmos", &["sw", "gate", "0", "0"], r#"{"vto":3,"kp":20}"#),
            ("D1", "diode", &["sw", "out"], r#"{"is":1e-9,"n":1.5}"#),
            ("VO", "vdc", &["out", "0"], r#"{"v":400}"#),
        ],
        &[("U1", "pfc_tm"), ("B1", "")],
        10e-3,
        2e-6,
    );
    let mut num = 0.0;
    let (mut sx, mut sy, mut sxy, mut sxx, mut syy) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for k in 0..20 {
        let (t0, t1) = (k as f64 * 0.5e-3, (k + 1) as f64 * 0.5e-3);
        let i = avg_between(&w, "I(L1)", t0, t1);
        let tm = 0.5 * (t0 + t1);
        let want = 0.5 * 170.0 * (2.0 * std::f64::consts::PI * 50.0 * tm).sin().abs() * 5e-6 / 5e-4;
        sx += want;
        sy += i;
        sxy += want * i;
        sxx += want * want;
        syy += i * i;
        num += 1.0;
    }
    let r = (num * sxy - sx * sy) / ((num * sxx - sx * sx).sqrt() * (num * syy - sy * sy).sqrt());
    assert!(r > 0.99, "correlation {r}");
    // amplitude: mean current within 10 % of 2 / pi x 0.85 A
    assert!(close(sy / num, 0.85 * 2.0 / std::f64::consts::PI, 0.1), "{}", sy / num);
}

/// The pfc_tm on-time follows COMP, so the controller asks for at least 20 steps per on-time (ton / 20) while the gate is
/// on. The limit was read once when the engine was built, with the gate still off, so it never applied (the on-time end was
/// then taken at a whole step, 1 us late against the JS engine's 0.5 us grid).
#[test]
fn pwmctl_pfc_steps_at_most_ton_over_20_while_the_gate_is_on() {
    let w = tran(
        &[
            ("V1", "vsin", &["ac", "ac2"], r#"{"amp":170,"freq":50}"#),
            ("RF", "res", &["ac2", "0"], r#"{"r":1e6}"#),
            ("B1", "bridge", &["ac", "ac2", "rect", "ret"], "{}"),
            ("RSH", "res", &["ret", "0"], r#"{"r":0.1}"#),
            ("E1", "vcvs", &["zcd", "0", "0", "ret"], r#"{"gain":10}"#),
            ("VCC", "vdc", &["vcc", "0"], r#"{"v":15}"#),
            ("VC", "vdc", &["comp", "0"], r#"{"v":1.5}"#),
            ("U1", "pwmctl", &["vcc", "0", "0", "comp", "0", "gate", "", "", "zcd"], r#"{"ton":1e-5,"ss_time":0}"#),
            ("L1", "ind", &["rect", "sw"], r#"{"l":5e-4}"#),
            ("M1", "nmos", &["sw", "gate", "0", "0"], r#"{"vto":3,"kp":20}"#),
            ("D1", "diode", &["sw", "out"], r#"{"is":1e-9,"n":1.5}"#),
            ("VO", "vdc", &["out", "0"], r#"{"v":400}"#),
        ],
        &[("U1", "pfc_tm"), ("B1", "")],
        3e-3,
        2e-6,
    );
    let g = wave(&w, "V(gate)");
    let mut on_steps = 0;
    for k in 1..w.t.len() {
        // both ends of the step well inside the on level (the edge itself moves in a few ns)
        if g[k - 1] > 12.0 && g[k] > 12.0 {
            on_steps += 1;
            let h = w.t[k] - w.t[k - 1];
            assert!(h <= 1e-5 / 20.0 * (1.0 + 1e-9), "step {h} s at t = {} s with the gate on", w.t[k]);
        }
    }
    assert!(on_steps > 100, "{on_steps} steps with the gate on");
}

fn llc_fundamental(f: f64) -> (f64, f64) {
    let fs = format!(r#"{{"fmin":{},"fmax":{f},"deadtime":1e-7}}"#, f * 0.999999);
    let w = tran(
        &[
            ("VB", "vdc", &["bus", "0"], r#"{"v":100}"#),
            ("VCC", "vdc", &["vcc", "0"], r#"{"v":12}"#),
            ("VBT", "vdc", &["boot", "sw"], r#"{"v":12}"#),
            ("U1", "pwmctl", &["vcc", "0", "0", "comp", "0", "gate", "", "", "", "sw", "boot", "ho", "lo"], &fs),
            ("S1", "vswitch", &["bus", "sw", "ho", "sw"], r#"{"ron":0.05,"roff":1e7,"von":6,"voff":5}"#),
            ("S2", "vswitch", &["sw", "0", "lo", "0"], r#"{"ron":0.05,"roff":1e7,"von":6,"voff":5}"#),
            ("D1", "diode", &["sw", "bus"], r#"{"is":1e-9,"n":1.5}"#),
            ("D2", "diode", &["0", "sw"], r#"{"is":1e-9,"n":1.5}"#),
            ("LR", "ind", &["sw", "n1"], r#"{"l":5e-5}"#),
            ("CR", "cap", &["n1", "n2"], r#"{"c":5e-8}"#),
            ("LM", "ind", &["n2", "0"], r#"{"l":2.5e-4}"#),
            ("RL", "res", &["n2", "0"], r#"{"r":100}"#),
        ],
        &[("U1", "llc")],
        1e-3,
        2e-7,
    );
    // fundamental of V(n2) and V(sw) over the last 20 periods
    let t1 = 1e-3;
    let t0 = t1 - 20.0 / f;
    let four = |name: &str| {
        let s = wave(&w, name);
        let (mut a, mut b) = (0.0, 0.0);
        for k in 1..w.t.len() {
            let (ta, tb) = (w.t[k - 1].max(t0), w.t[k].min(t1));
            if tb > ta {
                let tm = 0.5 * (ta + tb);
                let v = 0.5 * (s[k - 1] + s[k]);
                let ph = 2.0 * std::f64::consts::PI * f * tm;
                a += v * ph.cos() * (tb - ta);
                b += v * ph.sin() * (tb - ta);
            }
        }
        2.0 / (t1 - t0) * (a * a + b * b).sqrt()
    };
    (four("V(n2)"), four("V(sw)"))
}

/// LLC half-bridge (13-pin pwmctl: HO / LO with dead time) into Lr 50 uH, Cr 50 nF, Lm 250 uH,
/// 100 ohm: the measured gain V(n2) / V(sw) at the fundamental matches first-harmonic analysis
/// |Zp / (Zs + Zp)| below, at and above the series resonance (100.7 kHz).
#[test]
fn pwmctl_llc_gain_vs_frequency() {
    use std::f64::consts::PI;
    for f in [60e3, 100.7e3, 160e3] {
        let (vo, vsw) = llc_fundamental(f);
        // the half bridge swings the full bus: fundamental 2 Vbus / pi
        assert!(close(vsw, 2.0 * 100.0 / PI, 0.05), "{f}: vsw {vsw}");
        let wr = 2.0 * PI * f;
        let (zs_im, zp) = (wr * 5e-5 - 1.0 / (wr * 5e-8), {
            // Zp = j w Lm || R
            let (xl, r) = (wr * 2.5e-4, 100.0);
            let d = r * r + xl * xl;
            (r * xl * xl / d, r * r * xl / d)
        });
        let (zre, zim) = (zp.0, zp.1 + zs_im);
        let m = (zp.0 * zp.0 + zp.1 * zp.1).sqrt() / (zre * zre + zim * zim).sqrt();
        assert!(close(vo / vsw, m, 0.08), "{f}: gain {} vs FHA {m}", vo / vsw);
    }
}

/// HV9910-style buck LED driver: 24 V, three LEDs + 1 mH, low-side switch, peak current
/// vcs / Rs = 0.25 V / 0.5 ohm = 0.5 A at 100 kHz.
#[test]
fn ledctl_buck_cc_regulates_led_current() {
    let w = tran(
        &[
            ("V1", "vdc", &["in", "0"], r#"{"v":24}"#),
            ("U1", "ledctl", &["in", "0", "cs", "gate", ""], r#"{"vcs":0.25,"fsw":1e5}"#),
            ("D1", "led", &["in", "a1"], "{}"),
            ("D2", "led", &["a1", "a2"], "{}"),
            ("D3", "led", &["a2", "a3"], "{}"),
            ("L1", "ind", &["a3", "d"], r#"{"l":1e-3}"#),
            ("M1", "nmos", &["d", "gate", "cs", "cs"], r#"{"vto":2,"kp":20}"#),
            ("RS", "res", &["cs", "0"], r#"{"r":0.5}"#),
            ("DF", "diode", &["d", "in"], r#"{"is":1e-9,"n":1.5}"#),
        ],
        &[("U1", "buck_cc")],
        3e-3,
        1e-6,
    );
    let ipk = w.t.iter().zip(wave(&w, "I(L1)")).filter(|(t, _)| **t > 2e-3).map(|(_, i)| *i).fold(0.0, f64::max);
    assert!(close(ipk, 0.5, 0.06), "{ipk}");
    let iavg = avg_between(&w, "I(L1)", 2e-3, 3e-3);
    assert!(iavg > 0.4 && iavg < 0.5, "{iavg}");
}

/// Linear CC / CV charge controller with an external PMOS and 0.1 ohm sense resistor:
/// precharge (0.1 A below 3 V), constant current 1 A, constant voltage 4.2 V.
#[test]
fn chgctl_cccv_phases() {
    for (vb, want) in [(2.5, 0.1), (3.6, 1.0), (4.17, 0.3)] {
        let sv = format!(r#"{{"v":{vb}}}"#);
        let op = op_v(
            &[
                ("V1", "vdc", &["in", "0"], r#"{"v":5}"#),
                ("U1", "chgctl", &["in", "bat", "0", "cs", "gate"], r#"{"ichg":1,"rsense":0.1}"#),
                ("M1", "pmos", &["cs", "gate", "in", "in"], r#"{"vto":-1.5,"kp":5}"#),
                ("RS", "res", &["cs", "bat"], r#"{"r":0.1}"#),
                ("RB", "res", &["bat", "cell"], r#"{"r":0.1}"#),
                ("VB", "vdc", &["cell", "0"], &sv),
            ],
            &[("U1", "cccv")],
        );
        let i = (v(&op, "cs") - v(&op, "bat")) / 0.1;
        assert!(close(i, want, 0.03), "{vb}: {i} (bat {})", v(&op, "bat"));
    }
}

fn ripple_buck(variant: &str, params: &str) -> Waves {
    tran(
        &[
            ("V1", "vdc", &["in", "0"], r#"{"v":12}"#),
            ("U1", "pwmctl", &["in", "0", "fb", "comp", "0", "gate", "", "", ""], params),
            ("S1", "vswitch", &["in", "sw", "gate", "0"], r#"{"ron":0.05,"roff":1e7,"von":6,"voff":5}"#),
            ("D1", "diode", &["0", "sw"], r#"{"is":1e-8,"n":1.2}"#),
            ("L1", "ind", &["sw", "out"], r#"{"l":22e-6}"#),
            ("C1", "cap", &["out", "esr"], r#"{"c":22e-6}"#),
            ("RE", "res", &["esr", "0"], r#"{"r":0.05}"#),
            ("RL", "res", &["out", "0"], r#"{"r":5}"#),
            ("R1", "res", &["out", "fb"], r#"{"r":52500}"#),
            ("R2", "res", &["fb", "0"], r#"{"r":10000}"#),
        ],
        &[("U1", variant)],
        3e-3,
        1e-6,
    )
}

/// Ripple-based control: hysteretic (FB window 10 mV) and constant on-time (1 us, valley at
/// vref) bucks regulate 12 V -> 5 V on the ESR ripple of the output capacitor.
#[test]
fn pwmctl_hyst_and_cot_bucks() {
    let w = ripple_buck("hyst", r#"{"vref":0.8,"vhys":0.01,"ss_time":5e-4}"#);
    let vo = avg_between(&w, "V(out)", 2.5e-3, 3e-3);
    assert!(close(vo, 5.0, 2e-2), "hyst {vo}");
    let n = rising_crossings(&w, "V(gate)", 6.0).iter().filter(|&&t| t > 2.5e-3).count();
    assert!(n > 20, "hyst {n} pulses");
    let w = ripple_buck("cot", r#"{"vref":0.8,"ton":1e-6,"ss_time":5e-4}"#);
    let vo = avg_between(&w, "V(out)", 2.5e-3, 3e-3);
    assert!(close(vo, 5.0, 2e-2), "cot {vo}");
    // f = D / ton = (5 + Vd) / 12 / 1 us ~ 450 kHz
    let n = rising_crossings(&w, "V(gate)", 6.0).iter().filter(|&&t| t > 2.5e-3).count() as f64 / 0.5e-3;
    assert!(n > 3e5 && n < 6e5, "cot {n} Hz");
}

/// `dt_lo`: LO waits this long after HO turns off, HO waits `deadtime` after LO turns off; without it both wait `deadtime`.
#[test]
fn pwmctl_low_side_has_its_own_dead_time() {
    for (p, up, down) in [(r#""deadtime":5e-8,"dt_lo":3e-7"#, 5e-8, 3e-7), (r#""deadtime":2e-7"#, 2e-7, 2e-7)] {
        let q = format!(r#"{{"fsw":1e5,"dmax":0.5,"ss_time":0,{p}}}"#);
        let w = tran(
            &[
                ("V1", "vdc", &["in", "0"], r#"{"v":12}"#),
                ("VC", "vdc", &["comp", "0"], r#"{"v":2}"#),
                ("U1", "pwmctl", &["in", "0", "0", "comp", "0", "gate", "", "", "", "0", "in", "ho", "lo"], &q),
                ("RH", "res", &["ho", "0"], r#"{"r":1000}"#),
                ("RL", "res", &["lo", "0"], r#"{"r":1000}"#),
            ],
            &[("U1", "cmode")],
            6e-5,
            2e-9,
        );
        let (h, l) = (rising_crossings(&w, "V(ho)", 6.0), rising_crossings(&w, "V(lo)", 6.0));
        let falls = |n: &str| {
            let v = &w.series.iter().find(|s| s.name == n).unwrap().values;
            (1..w.t.len()).filter(|&k| v[k - 1] > 6.0 && v[k] <= 6.0).map(|k| w.t[k]).collect::<Vec<f64>>()
        };
        let (hf, lf) = (falls("V(ho)"), falls("V(lo)"));
        // from the last edge before each turn-on
        let gap = |on: f64, off: &[f64]| on - off.iter().copied().filter(|t| *t < on).fold(0.0, f64::max);
        let (gu, gd) = (gap(h[3], &lf), gap(l[3], &hf));
        assert!((gu - up).abs() < 1.5e-8 && (gd - down).abs() < 1.5e-8, "{p}: HO after {gu}, LO after {gd}");
    }
}

/// `fsw_v`: the clock follows the voltage at RT.
#[test]
fn pwmctl_clock_follows_rt() {
    for v in [0.5, 1.5] {
        let rt = format!(r#"{{"v":{v}}}"#);
        let w = tran(
            &[
                ("V1", "vdc", &["in", "0"], r#"{"v":12}"#),
                ("VR", "vdc", &["rt", "0"], &rt),
                ("VC", "vdc", &["comp", "0"], r#"{"v":2}"#),
                ("U1", "pwmctl", &["in", "0", "0", "comp", "0", "gate", "", "", "rt"], r#"{"fsw_v":2e5,"dmax":0.5,"ss_time":0}"#),
                ("RG", "res", &["gate", "0"], r#"{"r":1000}"#),
            ],
            &[("U1", "cmode")],
            2e-4,
            1e-7,
        );
        let t = rising_crossings(&w, "V(gate)", 6.0);
        let f = (t.len() - 2) as f64 / (t[t.len() - 1] - t[1]);
        assert!(close(f, 2e5 * v, 1e-2), "{f} Hz at {v} V");
    }
}

/// `ton_auto`: the on-time follows the duty, so the frequency holds `fsw` whatever the duty is.
#[test]
fn pwmctl_cot_holds_its_frequency() {
    for (f, lo, hi) in [(3e5, 2.9e5, 3.1e5), (5e5, 4.85e5, 5.15e5)] {
        let w = ripple_buck("cot", &format!(r#"{{"vref":0.8,"ton":1e-7,"ton_auto":1,"fsw":{f},"ss_time":5e-4}}"#));
        let vo = avg_between(&w, "V(out)", 2.5e-3, 3e-3);
        assert!(close(vo, 5.0, 2e-2), "{vo}");
        let n = rising_crossings(&w, "V(gate)", 6.0).iter().filter(|&&t| t > 2.5e-3).count() as f64 / 0.5e-3;
        assert!(n > lo && n < hi, "{n} Hz for {f} Hz");
    }
}

/// Detector template: a voltage detector as the live block runs it, `supervisor` variant `reset` with the thresholds
/// and the release delay of the Rohm BD45xx models: open drain with a pull-up, push-pull levels, clean from rest.
#[test]
fn detector_supervisor_open_drain_push_pull_and_release_delay() {
    // open drain with a 100 kOhm pull-up to 6 V: VDD 5 V -> 1.9 V at 0.2 ms -> 5 V at 0.5 ms. Low while detected,
    // released 100 ms after VDD crosses back above vth + hys = 2.42 V
    let w = tran(
        &[
            ("V1", "vpwl", &["vdd", "0"], r#"{"points":[[0,5],[0.2e-3,5],[0.201e-3,1.9],[0.5e-3,1.9],[0.501e-3,5],[0.3,5]]}"#),
            ("VP", "vdc", &["vpu", "0"], r#"{"v":6}"#),
            ("RP", "res", &["vout", "vpu"], r#"{"r":1e5}"#),
            ("U1", "supervisor", &["vdd", "0", "vout"], r#"{"vth":2.3,"hys":0.12,"delay":0.1,"rout":40,"open_drain":1}"#),
        ],
        &[("U1", "reset")],
        0.25,
        1e-4,
    );
    assert!(wave_at(&w, "V(vout)", 0.1e-3) > 5.5, "released: pulled up to 6 V, got {}", wave_at(&w, "V(vout)", 0.1e-3));
    assert!(wave_at(&w, "V(vout)", 0.4e-3) < 0.1, "detected: sunk to ground, got {}", wave_at(&w, "V(vout)", 0.4e-3));
    assert!(wave_at(&w, "V(vout)", 0.6e-3) < 0.1, "still in the release delay, got {}", wave_at(&w, "V(vout)", 0.6e-3));
    assert!(wave_at(&w, "V(vout)", 0.2) > 5.5, "released after the delay, got {}", wave_at(&w, "V(vout)", 0.2));
    let up = rising_crossings(&w, "V(vout)", 3.0);
    assert!(up.len() == 1 && (up[0] - 0.1005).abs() < 2e-3, "{up:?}");
    // push-pull from VDD behind rout: high at VDD, low at ground
    let op = op_v(
        &[
            ("V1", "vdc", &["vdd", "0"], r#"{"v":5}"#),
            ("U1", "supervisor", &["vdd", "0", "out"], r#"{"vth":2.3,"hys":0.12,"open_drain":0,"rout":40}"#),
            ("RL", "res", &["out", "0"], r#"{"r":1e6}"#),
        ],
        &[("U1", "reset")],
    );
    assert!(close(v(&op, "out"), 5.0, 5e-3), "{}", v(&op, "out"));
    let op = op_v(
        &[
            ("V1", "vdc", &["vdd", "0"], r#"{"v":1.9}"#),
            ("U1", "supervisor", &["vdd", "0", "out"], r#"{"vth":2.3,"hys":0.12,"open_drain":0,"rout":40}"#),
            ("RL", "res", &["out", "0"], r#"{"r":1e6}"#),
        ],
        &[("U1", "reset")],
    );
    assert!(v(&op, "out") < 0.05, "{}", v(&op, "out"));
    // from rest (uic): VDD rises through a 1 kOhm / 1 uF RC charged from 5 V; the capacitor has ic = 0, so there is no
    // operating point. VDD crosses 2.42 V at 0.657 ms, the release comes 1 ms later; low from rest, high after it
    let c = net_var(
        &[
            ("V1", "vdc", &["vin", "0"], r#"{"v":5}"#),
            ("R1", "res", &["vin", "vdd"], r#"{"r":1e3}"#),
            ("C1", "cap", &["vdd", "0"], r#"{"c":1e-6,"ic":0}"#),
            ("VP", "vdc", &["vpu", "0"], r#"{"v":5}"#),
            ("RP", "res", &["vout", "vpu"], r#"{"r":1e5}"#),
            ("U1", "supervisor", &["vdd", "0", "vout"], r#"{"vth":2.3,"hys":0.12,"delay":1e-3,"rout":40,"open_drain":1}"#),
        ],
        &[("U1", "reset")],
    );
    let w = analysis::tran(&c, 8e-3, 2e-6).unwrap();
    assert!(wave_at(&w, "V(vout)", 0.2e-3) < 0.2, "detected from rest: {}", wave_at(&w, "V(vout)", 0.2e-3));
    assert!(wave_at(&w, "V(vout)", 1.4e-3) < 0.2, "still in the release delay: {}", wave_at(&w, "V(vout)", 1.4e-3));
    assert!(wave_at(&w, "V(vout)", 2.2e-3) > 4.5, "released after the delay: {}", wave_at(&w, "V(vout)", 2.2e-3));
    let up = rising_crossings(&w, "V(vout)", 2.5);
    assert!(up.len() == 1 && (up[0] - 1.657e-3).abs() < 3e-5, "{up:?}");
}
