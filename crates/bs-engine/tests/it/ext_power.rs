//! ldo, buckic, loadsw, ws2812 (DEVICES_EXT B3, B5, B6).
use crate::common;
use bs_engine::analysis;
use bs_engine::*;
use common::*;

type P<'a> = (&'a str, &'a str, &'a [&'a str], &'a str);

fn op_v(parts: &[P], var: &[(&str, &str)]) -> OpResult {
    analysis::op(&net_var(parts, var)).unwrap_or_else(|d| panic!("{d:#?}"))
}

fn ldo3(vin: f64, rl: f64) -> OpResult {
    let (vi, r) = (format!(r#"{{"v":{vin}}}"#), format!(r#"{{"r":{rl}}}"#));
    op_v(&[("V1", "vdc", &["in", "0"], &vi), ("U1", "ldo", &["in", "0", "out"], "{}"), ("RL", "res", &["out", "0"], &r)], &[("U1", "fixed3")])
}

#[test]
fn ldo_regulation_dropout_current_limit() {
    // regulation: 3.3 V minus 100 mA * rout 0.02
    let op = ldo3(5.0, 33.0);
    assert!(close(v(&op, "out"), 3.3 - 0.02 * 3.3 / 33.0, 2e-4), "{}", v(&op, "out"));
    // input current = load + iq
    let k = op.part_ids.iter().position(|p| p == "U1").unwrap();
    assert!(close(op.pin_i[k][0], v(&op, "out") / 33.0 + 50e-6, 1e-3), "{}", op.pin_i[k][0]);
    // dropout: vout = vin - i rdo (rdo = 0.3 / 0.6)
    let op = ldo3(3.3, 33.0);
    assert!(close(v(&op, "out"), 3.3 * 33.0 / 33.5, 2e-3), "{}", v(&op, "out"));
    // current limit 0.6 A into 1 ohm
    let op = ldo3(5.0, 1.0);
    assert!(close(v(&op, "out"), 0.6, 1e-2), "{}", v(&op, "out"));
}

#[test]
fn ldo_adj_en_neg_pg() {
    // LM317: Vout = 1.25 (1 + R2/R1) + iadj R2
    let op = op_v(
        &[("V1", "vdc", &["in", "0"], r#"{"v":12}"#), ("U1", "ldo", &["adj", "out", "in"], "{}"), ("R1", "res", &["out", "adj"], r#"{"r":240}"#), ("R2", "res", &["adj", "0"], r#"{"r":720}"#)],
        &[("U1", "adj3")],
    );
    let want = 1.25 * 4.0 + 50e-6 * 720.0;
    assert!(close(v(&op, "out"), want, 2e-3), "{} {want}", v(&op, "out"));
    // EN low: off; EN high: on
    for (en, on) in [(0.0, false), (3.3, true)] {
        let e = format!(r#"{{"v":{en}}}"#);
        let op = op_v(
            &[("V1", "vdc", &["in", "0"], r#"{"v":5}"#), ("VE", "vdc", &["en", "0"], &e), ("U1", "ldo", &["in", "0", "en", "", "out"], "{}"), ("RL", "res", &["out", "0"], r#"{"r":100}"#)],
            &[("U1", "en5")],
        );
        assert_eq!(v(&op, "out") > 3.0, on, "{}", v(&op, "out"));
    }
    // 7905
    let op = op_v(&[("V1", "vdc", &["in", "0"], r#"{"v":-9}"#), ("U1", "ldo", &["0", "in", "out"], "{}"), ("RL", "res", &["out", "0"], r#"{"r":100}"#)], &[("U1", "neg3")]);
    assert!(close(v(&op, "out"), -5.0, 2e-3), "{}", v(&op, "out"));
    // PG released when OUT is up (pull-up 10 k)
    let op = op_v(
        &[
            ("V1", "vdc", &["in", "0"], r#"{"v":5}"#),
            ("U1", "ldo", &["in", "out", "in", "pg", "0"], "{}"),
            ("RL", "res", &["out", "0"], r#"{"r":100}"#),
            ("RP", "res", &["in", "pg"], r#"{"r":1e4}"#),
        ],
        &[("U1", "en_pg")],
    );
    assert!(v(&op, "pg") > 4.9, "{}", v(&op, "pg"));
}

#[test]
fn ldo_adj5_ground_referenced_adjust() {
    // MIC29752 / COS29752 pinout EN, IN, GND, OUT, ADJ: Vout = 1.24 (1 + 9.09k / 806) = 15.22 V
    let ckt = |en: f64, inject: f64, load: f64| {
        let ven = format!(r#"{{"v":{en}}}"#);
        let iinj = format!(r#"{{"i":{inject}}}"#);
        let rl = format!(r#"{{"r":{load}}}"#);
        op_v(
            &[
                ("V1", "vdc", &["in", "0"], r#"{"v":16}"#),
                ("VE", "vdc", &["en", "0"], &ven),
                ("U1", "ldo", &["en", "in", "0", "out", "adj"], r#"{"ven_on":1.6,"ilim":9.5,"vdo":0.43,"gm":600}"#),
                ("R1", "res", &["out", "adj"], r#"{"r":9090}"#),
                ("R2", "res", &["adj", "0"], r#"{"r":806}"#),
                ("RL", "res", &["out", "0"], &rl),
                ("I1", "idc", &["adj", "0"], &iinj),
            ],
            &[("U1", "adj5")],
        )
    };
    let op = ckt(3.3, 0.0, 100.0);
    assert!(close(v(&op, "out"), 1.24 * (1.0 + 9090.0 / 806.0), 2e-3), "{}", v(&op, "out"));
    assert!(close(v(&op, "adj"), 1.24, 1e-3), "{}", v(&op, "adj"));
    // load regulation: gm 600 A/V at ADJ ~ the datasheet 0.2 % (20 mOhm) at 15 V
    let op5 = ckt(3.3, 0.0, 3.0);
    assert!(close(v(&op5, "out"), 15.22 - 5.07 / (600.0 * 806.0 / 9896.0), 5e-3), "{}", v(&op5, "out"));
    // current pushed into ADJ (the CV / CC op-amps through a diode) lowers the output:
    // Vout = 1.24 + 9.09k (1.24 / 806 - I)
    let opi = ckt(3.3, 1e-3, 100.0);
    assert!(close(v(&opi, "out"), 1.24 + 9090.0 * (1.24 / 806.0 - 1e-3), 3e-3), "{}", v(&opi, "out"));
    // enough injection turns the pass element off: the load pulls OUT to 0
    let opx = ckt(3.3, 2e-3, 100.0);
    assert!(v(&opx, "out") < 0.1, "{}", v(&opx, "out"));
    // EN low (datasheet: off below 0.8 V)
    let opd = ckt(0.5, 0.0, 100.0);
    assert!(v(&opd, "out") < 0.1, "{}", v(&opd, "out"));
}

#[test]
fn buck_regulates_with_the_external_divider() {
    // 12 V -> 3.3 V: FB divider 31.25 k / 10 k (vref 0.8), 22 uH, 47 uF, 10 ohm load
    let c = net_var(
        &[
            ("V1", "vdc", &["in", "0"], r#"{"v":12}"#),
            ("U1", "buckic", &["in", "sw", "0", "fb", "in", ""], r#"{"ss_time":1e-3}"#),
            ("L1", "ind", &["sw", "out"], r#"{"l":22e-6}"#),
            ("C1", "cap", &["out", "0"], r#"{"c":47e-6}"#),
            ("RL", "res", &["out", "0"], r#"{"r":10}"#),
            ("R1", "res", &["out", "fb"], r#"{"r":31250}"#),
            ("R2", "res", &["fb", "0"], r#"{"r":10000}"#),
        ],
        &[("U1", "async")],
    );
    let op = analysis::op(&c).unwrap();
    assert!(close(v(&op, "out"), 3.3, 1e-3), "{}", v(&op, "out"));
    // averaged power balance: input power = output power + ron losses + iq
    let k = op.part_ids.iter().position(|p| p == "U1").unwrap();
    let pin = 12.0 * op.pin_i[k][0];
    let pout = 3.3f64.powi(2) / 10.0 + 3.3f64.powi(2) / 41250.0;
    assert!(pin > pout && pin < pout * 1.05 + 12.0 * 0.6e-3, "{pin} {pout}");
    // start-up from EN at t = 0: soft start, no large overshoot, settles
    let c2 = net_var(
        &[
            ("V1", "vdc", &["in", "0"], r#"{"v":12}"#),
            ("VE", "vpulse", &["en", "0"], r#"{"v1":0,"v2":5,"delay":1e-4,"rise":1e-6,"width":1,"period":2}"#),
            ("U1", "buckic", &["in", "sw", "0", "fb", "en", ""], r#"{"ss_time":1e-3}"#),
            ("L1", "ind", &["sw", "out"], r#"{"l":22e-6}"#),
            ("C1", "cap", &["out", "0"], r#"{"c":47e-6}"#),
            ("RL", "res", &["out", "0"], r#"{"r":10}"#),
            ("R1", "res", &["out", "fb"], r#"{"r":31250}"#),
            ("R2", "res", &["fb", "0"], r#"{"r":10000}"#),
        ],
        &[("U1", "async")],
    );
    let w = analysis::tran(&c2, 5e-3, 1e-5).unwrap();
    let vmax = wave(&w, "V(out)").iter().cloned().fold(0.0, f64::max);
    assert!(vmax < 3.3 * 1.1, "overshoot {vmax}");
    assert!(close(wave_at(&w, "V(out)", 5e-3), 3.3, 5e-3), "{}", wave_at(&w, "V(out)", 5e-3));
    assert!(wave_at(&w, "V(out)", 0.5e-3) < 2.5, "soft start {}", wave_at(&w, "V(out)", 0.5e-3));
}

#[test]
fn sync_buck_loss_weights_both_switches_by_the_duty() {
    // 12 V -> 1.2 V at 10 A, 21 mohm high side, 8 mohm low side: the inductor current is 90 % of the time in the low
    // side, so the loss is 100 A2 x 9.3 mohm. The averaged form took 21 mohm all the time, 2.1 W instead of 0.93 W.
    let c = net_var(
        &[
            ("V1", "vdc", &["in", "0"], r#"{"v":12}"#),
            ("U1", "buckic", &["in", "sw", "0", "fb", "in", "", ""], r#"{"vref":1.2,"ilim":15,"ron_hs":0.021,"ron_ls":0.008,"iq":0}"#),
            ("L1", "ind", &["sw", "fb"], r#"{"l":1e-6}"#),
            ("C1", "cap", &["fb", "0"], r#"{"c":1e-4}"#),
            ("IL", "idc", &["0", "fb"], r#"{"i":10}"#),
        ],
        &[("U1", "sync")],
    );
    let op = analysis::op(&c).unwrap_or_else(|d| panic!("{d:#?}"));
    let k = op.part_ids.iter().position(|p| p == "U1").unwrap();
    let loss = 12.0 * op.pin_i[k][0] + v(&op, "sw") * op.pin_i[k][1];
    assert!((loss - 0.93).abs() < 0.01, "loss {loss} W");
}

#[test]
fn unloaded_buck_regulates_and_draws_its_own_supply_current() {
    // 5 V -> 1.8 V into its 22.5 kohm divider (80 uA), limit 5.5 A, iq 4 uA. The current command ran through two smooth
    // floors that left 275 uA: the output rose to 4.75 V and the input drew 209 uA. Node voltages settled to 0.1 % left
    // the input current tens of microamperes off as well.
    for var in ["async", "sync", "module"] {
        let mut pins = vec!["in", "sw", "0", "fb", "en", ""];
        if var == "sync" {
            pins.push("");
        }
        let c = net_var(
            &[
                ("V1", "vdc", &["in", "0"], r#"{"v":5}"#),
                ("VE", "vdc", &["en", "0"], r#"{"v":5}"#),
                ("U1", "buckic", &pins, r#"{"ilim":5.5,"iq":4e-6}"#),
                ("L1", "ind", &["sw", "out"], r#"{"l":1e-5}"#),
                ("C1", "cap", &["out", "0"], r#"{"c":2.2e-5}"#),
                ("R1", "res", &["out", "fb"], r#"{"r":12500}"#),
                ("R2", "res", &["fb", "0"], r#"{"r":10000}"#),
            ],
            &[("U1", var)],
        );
        let op = analysis::op(&c).unwrap_or_else(|d| panic!("{var} {d:#?}"));
        assert!(close(v(&op, "out"), 1.8, 1e-3), "{var} OUT {}", v(&op, "out"));
        let i = -op.pin_i[op.part_ids.iter().position(|p| p == "V1").unwrap()][0];
        // 80 uA x 1.8 / 5 through the converter, 4 uA of its own, 1 uS at SW
        assert!((i - 33.5e-6).abs() < 1e-6, "{var} input current {i}");
    }
}

#[test]
fn buck_module_fpwm_sinks_with_ilim_neg() {
    // output precharged to 5 V above a 3.3 V setpoint, no load: a PFM / diode-emulation buck (ilim_neg 0) cannot pull
    // it down; a forced-PWM one (LMR51450FN: -2.5 A negative limit) sinks it back to 3.3 V
    let run = |ineg: f64| {
        let c = net_var(
            &[
                ("V1", "vdc", &["in", "0"], r#"{"v":12}"#),
                ("U1", "buckic", &["in", "sw", "0", "fb", "in", ""], &format!(r#"{{"ss_time":1e-4,"ilim":8,"ilim_neg":{ineg}}}"#)),
                ("L1", "ind", &["sw", "out"], r#"{"l":15e-6}"#),
                ("C1", "cap", &["out", "0"], r#"{"c":47e-6,"ic":5}"#),
                ("R1", "res", &["out", "fb"], r#"{"r":31250}"#),
                ("R2", "res", &["fb", "0"], r#"{"r":10000}"#),
            ],
            &[("U1", "module")],
        );
        let w = analysis::tran(&c, 3e-3, 1e-5).unwrap();
        (wave_at(&w, "V(out)", 3e-3), wave(&w, "I(L1)").iter().cloned().fold(0.0, f64::min))
    };
    let (v0, imin0) = run(0.0);
    assert!(v0 > 4.9 && imin0 > -0.01, "PFM: {v0} V, {imin0} A");
    let (v1, imin1) = run(2.5);
    assert!(close(v1, 3.3, 5e-3) && imin1 < -0.1 && imin1 > -2.6, "FPWM: {v1} V, {imin1} A");
}

#[test]
fn efuse_ramps_into_a_resistor_in_ordinary_steps() {
    // 2.7 mohm, 12 V, 1 kohm and no capacitor: 1.6 ms up, 1.6 ms down. The ramp down took 2 ns steps, 23 us of it 5,000 points.
    let c = net_var(
        &[
            ("V1", "vdc", &["in", "0"], r#"{"v":12}"#),
            ("VE", "vpulse", &["en", "0"], r#"{"v1":0,"v2":2,"delay":1e-4,"rise":1e-6,"fall":1e-6,"width":3e-3,"period":1}"#),
            ("U1", "loadsw", &["in", "out", "en", "il", "0"], r#"{"ron":0.0027,"von":1.2,"k_ilim":1494,"t_rise":1.6e-3,"qod":0}"#),
            ("RI", "res", &["il", "0"], r#"{"r":182}"#),
            ("RL", "res", &["out", "0"], r#"{"r":1000}"#),
        ],
        &[("U1", "efuse")],
    );
    let w = analysis::tran(&c, 6e-3, 6e-6).unwrap_or_else(|d| panic!("{d:#?}"));
    assert!(w.t.len() < 5000, "{} points", w.t.len());
    let mid = 3.1e-3 + 0.8e-3;
    assert!((wave_at(&w, "V(out)", mid) - 6.0).abs() < 0.1, "half way down {}", wave_at(&w, "V(out)", mid));
    assert!((wave_at(&w, "V(out)", 0.9e-3) - 6.0).abs() < 0.1, "half way up {}", wave_at(&w, "V(out)", 0.9e-3));
    assert!(wave_at(&w, "V(out)", 5.5e-3).abs() < 0.01);
}

#[test]
fn load_switch_efuse_ideal_diode() {
    let c = net_var(
        &[
            ("V1", "vdc", &["in", "0"], r#"{"v":5}"#),
            ("VO", "vpulse", &["on", "0"], r#"{"v1":0,"v2":3.3,"delay":1e-3,"rise":1e-6,"width":3e-3,"period":10}"#),
            ("U1", "loadsw", &["in", "out", "on", "0"], "{}"),
            ("RL", "res", &["out", "0"], r#"{"r":10}"#),
            ("CL", "cap", &["out", "0"], r#"{"c":1e-6}"#),
        ],
        &[("U1", "loadsw")],
    );
    let w = analysis::tran(&c, 6e-3, 2e-5).unwrap();
    assert!(wave_at(&w, "V(out)", 0.9e-3).abs() < 1e-3);
    assert!(close(wave_at(&w, "V(out)", 3e-3), 5.0 * 10.0 / 10.03, 1e-4), "{}", wave_at(&w, "V(out)", 3e-3));
    // ramps over t_rise (1 ms, smoothstep): half way at 1.5 ms
    let mid = wave_at(&w, "V(out)", 1.5e-3);
    assert!((mid - 2.5).abs() < 0.1, "{mid}");
    // off at 4 ms: quick output discharge (100 ohm || 10 ohm)
    assert!(wave_at(&w, "V(out)", 5.5e-3) < 0.05, "{}", wave_at(&w, "V(out)", 5.5e-3));
    // efuse: R_ILIM 100 k -> 1 A limit into a 0.5 ohm short, trips after t_flt
    let c = net_var(
        &[
            ("V1", "vdc", &["in", "0"], r#"{"v":5}"#),
            ("VO", "vpulse", &["en", "0"], r#"{"v1":0,"v2":3.3,"delay":1e-4,"rise":1e-6,"width":1,"period":10}"#),
            ("U1", "loadsw", &["in", "out", "en", "il", "0"], r#"{"t_rise":1e-4}"#),
            ("RI", "res", &["il", "0"], r#"{"r":1e5}"#),
            ("RL", "res", &["out", "0"], r#"{"r":0.5}"#),
        ],
        &[("U1", "efuse")],
    );
    let w = analysis::tran(&c, 3e-3, 1e-5).unwrap();
    let i = wave_at(&w, "I(RL)", 0.6e-3);
    assert!(close(i, 1.0, 2e-2), "{i}");
    assert!(wave_at(&w, "I(RL)", 2.5e-3).abs() < 1e-3, "{}", wave_at(&w, "I(RL)", 2.5e-3));
    // ideal diode blocks reverse current
    let op = op_v(
        &[("V1", "vdc", &["in", "0"], r#"{"v":3}"#), ("V2", "vdc", &["out", "0"], r#"{"v":5}"#), ("U1", "loadsw", &["in", "out", "in", "0"], "{}")],
        &[("U1", "ideal_diode")],
    );
    let k = op.part_ids.iter().position(|p| p == "U1").unwrap();
    assert!(op.pin_i[k][1].abs() < 1e-6, "{}", op.pin_i[k][1]);
}

/// Switch template: the plain load switch with an internal current limit (`ilim`), the enable hysteresis (`von_hys`)
/// and an active-low enable (`en_low`), from an operating point and from rest (uic).
#[test]
fn load_switch_internal_limit_hysteresis_and_active_low_enable() {
    // internal current limit set on the part: 2 A into 0.5 ohm -> 1.0 V; an unset ilim leaves the switch ohmic
    // (5 V into 0.5 + 0.03 ohm: 9.43 A)
    let op = op_v(
        &[("V1", "vdc", &["in", "0"], r#"{"v":5}"#), ("VON", "vdc", &["on", "0"], r#"{"v":3.3}"#), ("U1", "loadsw", &["in", "out", "on", "0"], r#"{"ilim":2,"qod":0}"#), ("RL", "res", &["out", "0"], r#"{"r":0.5}"#)],
        &[("U1", "loadsw")],
    );
    assert!(close(v(&op, "out"), 1.0, 2e-2), "{}", v(&op, "out"));
    let op = op_v(
        &[("V1", "vdc", &["in", "0"], r#"{"v":5}"#), ("VON", "vdc", &["on", "0"], r#"{"v":3.3}"#), ("U1", "loadsw", &["in", "out", "on", "0"], r#"{"qod":0}"#), ("RL", "res", &["out", "0"], r#"{"r":0.5}"#)],
        &[("U1", "loadsw")],
    );
    assert!(close(v(&op, "out"), 5.0 * 0.5 / 0.53, 2e-2), "{}", v(&op, "out"));
    // enable hysteresis (von 1.0, von_hys 0.2): 0.9 V does not turn it on; after 1.1 V it stays on at 0.9 V; 0.7 V off
    let c = net_var(
        &[
            ("V1", "vdc", &["in", "0"], r#"{"v":5}"#),
            ("VE", "vpwl", &["on", "0"], r#"{"points":[[0,0],[0.5e-3,0],[0.501e-3,0.9],[1e-3,0.9],[1.001e-3,1.1],[1.5e-3,1.1],[1.501e-3,0.9],[2e-3,0.9],[2.001e-3,0.7],[2.5e-3,0.7]]}"#),
            ("U1", "loadsw", &["in", "out", "on", "0"], r#"{"von":1,"von_hys":0.2,"t_rise":5e-5,"qod":0}"#),
            ("RL", "res", &["out", "0"], r#"{"r":50}"#),
        ],
        &[("U1", "loadsw")],
    );
    let w = analysis::tran(&c, 2.4e-3, 2e-6).unwrap();
    assert!(wave_at(&w, "V(out)", 0.9e-3) < 0.1, "0.9 V before the turn-on threshold: {}", wave_at(&w, "V(out)", 0.9e-3));
    assert!(wave_at(&w, "V(out)", 1.4e-3) > 4.9, "1.1 V turns it on: {}", wave_at(&w, "V(out)", 1.4e-3));
    assert!(wave_at(&w, "V(out)", 1.9e-3) > 4.9, "0.9 V keeps it on (hysteresis): {}", wave_at(&w, "V(out)", 1.9e-3));
    assert!(wave_at(&w, "V(out)", 2.4e-3) < 0.1, "0.7 V turns it off: {}", wave_at(&w, "V(out)", 2.4e-3));
    // active-low enable (en_low 1, von 0.8, von_hys 0.2): on at 0.7 V, off at 1.1 V; 0.9 V keeps it on once on
    let c = net_var(
        &[
            ("V1", "vdc", &["in", "0"], r#"{"v":5}"#),
            ("VE", "vpwl", &["on", "0"], r#"{"points":[[0,5],[0.5e-3,5],[0.501e-3,0.9],[1e-3,0.9],[1.001e-3,0.7],[1.5e-3,0.7],[1.501e-3,0.9],[2e-3,0.9],[2.001e-3,1.1],[2.5e-3,1.1]]}"#),
            ("U1", "loadsw", &["in", "out", "on", "0"], r#"{"von":0.8,"von_hys":0.2,"en_low":1,"t_rise":5e-5,"qod":0}"#),
            ("RL", "res", &["out", "0"], r#"{"r":50}"#),
        ],
        &[("U1", "loadsw")],
    );
    let w = analysis::tran(&c, 2.4e-3, 2e-6).unwrap();
    assert!(wave_at(&w, "V(out)", 0.9e-3) < 0.1, "0.9 V above the active-low turn-on threshold 0.8 V: {}", wave_at(&w, "V(out)", 0.9e-3));
    assert!(wave_at(&w, "V(out)", 1.4e-3) > 4.9, "0.7 V turns it on: {}", wave_at(&w, "V(out)", 1.4e-3));
    assert!(wave_at(&w, "V(out)", 1.9e-3) > 4.9, "0.9 V keeps it on (off only above 1.0 V): {}", wave_at(&w, "V(out)", 1.9e-3));
    assert!(wave_at(&w, "V(out)", 2.4e-3) < 0.1, "1.1 V turns it off: {}", wave_at(&w, "V(out)", 2.4e-3));
    // from rest (uic): an output capacitor with ic = 0, the active-low enable, the internal limit and the hysteresis; no
    // operating point is solved, and the switch still turns on and limits
    let c = net_var(
        &[
            ("V1", "vdc", &["in", "0"], r#"{"v":5}"#),
            ("VE", "vpwl", &["on", "0"], r#"{"points":[[0,3.3],[1e-3,3.3],[1.001e-3,0],[4e-3,0]]}"#),
            ("U1", "loadsw", &["in", "out", "on", "0"], r#"{"ron":0.03,"t_rise":1e-4,"von":0.8,"von_hys":0.4,"en_low":1,"ilim":1.5,"qod":0}"#),
            ("RL", "res", &["out", "0"], r#"{"r":1}"#),
            ("CO", "cap", &["out", "0"], r#"{"c":1e-6,"ic":0}"#),
        ],
        &[("U1", "loadsw")],
    );
    let w = analysis::tran(&c, 4e-3, 2e-6).unwrap();
    // 5 V into 1 ohm would be 5 A; the internal limit holds it at 1.5 A -> 1.5 V
    let vo = wave_at(&w, "V(out)", 3.5e-3);
    assert!(close(vo, 1.5, 3e-2), "{}", vo);
    assert!(wave_at(&w, "V(out)", 0.5e-3).abs() < 0.2, "off from rest: {}", wave_at(&w, "V(out)", 0.5e-3));
}
/// Switch template: a gate-input high-side switch (`von_ref` 1): the control pin is a gate that must stand `von`
/// above VIN (the high-side N-FET gate of a half-bridge power stage); from an operating point and from rest (uic).
#[test]
fn load_switch_gate_input_threshold_is_above_vin() {
    // 5 V rail, von 2.1 V above VIN: gate 0 V and 6.5 V (1.5 V above) are off; 8.5 V (3.5 V above) and 15 V are on
    let c = net_var(
        &[
            ("V1", "vdc", &["in", "0"], r#"{"v":5}"#),
            ("VE", "vpwl", &["on", "0"], r#"{"points":[[0,0],[0.5e-3,0],[0.501e-3,6.5],[1e-3,6.5],[1.001e-3,8.5],[1.5e-3,8.5],[1.501e-3,5],[2e-3,5],[2.001e-3,15],[2.5e-3,15]]}"#),
            ("U1", "loadsw", &["in", "out", "on", "0"], r#"{"ron":0.05,"t_rise":5e-5,"von":2.1,"von_ref":1,"qod":0}"#),
            ("RL", "res", &["out", "0"], r#"{"r":50}"#),
        ],
        &[("U1", "loadsw")],
    );
    let w = analysis::tran(&c, 2.4e-3, 2e-6).unwrap();
    assert!(wave_at(&w, "V(out)", 0.4e-3) < 0.1, "gate 0 V: {}", wave_at(&w, "V(out)", 0.4e-3));
    assert!(wave_at(&w, "V(out)", 0.9e-3) < 0.1, "gate 6.5 V is 1.5 V above VIN, below von 2.1: {}", wave_at(&w, "V(out)", 0.9e-3));
    assert!(wave_at(&w, "V(out)", 1.4e-3) > 4.9, "gate 8.5 V is 3.5 V above VIN: {}", wave_at(&w, "V(out)", 1.4e-3));
    assert!(wave_at(&w, "V(out)", 1.9e-3) < 0.1, "gate 5 V equals VIN: {}", wave_at(&w, "V(out)", 1.9e-3));
    assert!(wave_at(&w, "V(out)", 2.4e-3) > 4.9, "gate 15 V: {}", wave_at(&w, "V(out)", 2.4e-3));
    // 12 V rail: gate at the rail is off; 14.5 V (2.5 V above) is on
    let op = op_v(
        &[
            ("V1", "vdc", &["in", "0"], r#"{"v":12}"#),
            ("VG", "vdc", &["on", "0"], r#"{"v":12}"#),
            ("U1", "loadsw", &["in", "out", "on", "0"], r#"{"ron":0.05,"von":2.1,"von_ref":1,"qod":0}"#),
            ("RL", "res", &["out", "0"], r#"{"r":120}"#),
        ],
        &[("U1", "loadsw")],
    );
    assert!(v(&op, "out") < 0.1, "gate at the rail: {}", v(&op, "out"));
    let op = op_v(
        &[
            ("V1", "vdc", &["in", "0"], r#"{"v":12}"#),
            ("VG", "vdc", &["on", "0"], r#"{"v":14.5}"#),
            ("U1", "loadsw", &["in", "out", "on", "0"], r#"{"ron":0.05,"von":2.1,"von_ref":1,"qod":0}"#),
            ("RL", "res", &["out", "0"], r#"{"r":120}"#),
        ],
        &[("U1", "loadsw")],
    );
    assert!(close(v(&op, "out"), 12.0 * 120.0 / 120.002, 5e-2), "gate 2.5 V above the rail: {}", v(&op, "out"));
    // from rest (uic): gate 10 V above the rail from a 1 uF output capacitor with ic = 0
    let c = net_var(
        &[
            ("V1", "vdc", &["in", "0"], r#"{"v":5}"#),
            ("VE", "vpwl", &["on", "0"], r#"{"points":[[0,0],[1e-3,0],[1.001e-3,15],[3e-3,15]]}"#),
            ("U1", "loadsw", &["in", "out", "on", "0"], r#"{"ron":0.05,"t_rise":1e-4,"von":2.1,"von_ref":1,"qod":0}"#),
            ("RL", "res", &["out", "0"], r#"{"r":50}"#),
            ("CO", "cap", &["out", "0"], r#"{"c":1e-6,"ic":0}"#),
        ],
        &[("U1", "loadsw")],
    );
    let w = analysis::tran(&c, 3e-3, 2e-6).unwrap();
    assert!(wave_at(&w, "V(out)", 0.5e-3).abs() < 0.2, "off from rest: {}", wave_at(&w, "V(out)", 0.5e-3));
    assert!(wave_at(&w, "V(out)", 2.8e-3) > 4.9, "gate 10 V above the rail from rest: {}", wave_at(&w, "V(out)", 2.8e-3));
}
/// Report aYrpzZMKL5 (1.0.0): an eFuse's dV/dt pin sets a constant slew (TPS2595 class: dV/dt = I_dVdt / C_dVdt), so
/// the output ramps linearly over t_rise and the inrush into C_OUT is C V(IN) / t_rise. The smoothstep edge peaked at
/// 1.5 times that: 0.300 A instead of 0.200 A here (5 V over 2.5 ms into 100 uF).
#[test]
fn efuse_soft_start_is_a_linear_ramp() {
    let c = net_var(
        &[
            ("V1", "vdc", &["in", "0"], r#"{"v":5}"#),
            ("VE", "vpulse", &["en", "0"], r#"{"v1":0,"v2":3.3,"delay":1e-3,"rise":1e-7,"width":1,"period":10}"#),
            ("U1", "loadsw", &["in", "out", "en", "il", "0"], r#"{"t_rise":2.5e-3,"ron":0.0282,"qod":0}"#),
            ("RI", "res", &["il", "0"], r#"{"r":1e4}"#),
            ("CO", "cap", &["out", "0"], r#"{"c":1e-4}"#),
            ("RL", "res", &["out", "0"], r#"{"r":50}"#),
        ],
        &[("U1", "efuse")],
    );
    let w = analysis::tran(&c, 5e-3, 2e-6).unwrap();
    // 2 V/ms from EN on: 0.25 V at 0.125 ms, 2.5 V at 1.25 ms, 4.75 V at 2.375 ms
    for (dt, v) in [(0.125e-3, 0.25), (1.25e-3, 2.5), (2.375e-3, 4.75)] {
        let got = wave_at(&w, "V(out)", 1e-3 + dt);
        assert!((got - v).abs() < 0.02, "V(out) {dt} s after EN: {got}, want {v}");
    }
    // the capacitor current is flat at C dV/dt = 0.200 A over the ramp, never the smoothstep's 0.300 A peak
    let peak = wave(&w, "I(CO)").iter().zip(&w.t).filter(|(_, &t)| t > 1e-3 && t < 3.5e-3).map(|(i, _)| i.abs()).fold(0.0, f64::max);
    assert!((peak - 0.2).abs() < 0.01, "peak I(CO) {peak}");
    let mid = wave_at(&w, "I(CO)", 1e-3 + 0.3e-3).abs();
    assert!((mid - 0.2).abs() < 0.01, "I(CO) early in the ramp {mid}");
}

#[test]
fn ws2812_decodes_and_forwards() {
    // GRB 0x10, 0xff, 0x00 then 24 more bits for the next LED, then reset
    let bits: Vec<u8> = {
        let w: u32 = 0x10ff00;
        let mut v: Vec<u8> = (0..24).rev().map(|k| ((w >> k) & 1) as u8).collect();
        v.extend((0..24).map(|k| (k % 2) as u8));
        v
    };
    let mut pts = vec!["[0,0]".to_string()];
    let mut t = 1e-6;
    for b in &bits {
        let th = if *b == 1 { 0.8e-6 } else { 0.4e-6 };
        pts.push(format!("[{t},0]"));
        pts.push(format!("[{},5]", t + 10e-9));
        pts.push(format!("[{},5]", t + th));
        pts.push(format!("[{},0]", t + th + 10e-9));
        t += 1.25e-6;
    }
    let src = format!(r#"{{"points":[{}]}}"#, pts.join(","));
    let c = net_var(
        &[("V5", "vdc", &["v5", "0"], r#"{"v":5}"#), ("VD", "vpwl", &["din", "0"], &src), ("U1", "ws2812", &["v5", "dout", "0", "din"], "{}"), ("RL", "res", &["dout", "0"], r#"{"r":1e5}"#)],
        &[("U1", "ws2812b")],
    );
    let mut l = Live::new(&c).unwrap();
    l.set_dt(5e-8);
    l.advance(t + 60e-6, 1e9);
    let k = l.circuit().part_index("U1").unwrap();
    let f = l.frame();
    let get = |n: &str| f.extra[k][f.extra_names[k].iter().position(|x| x == n).unwrap()];
    assert_eq!((get("r"), get("g"), get("b")), (255.0, 16.0, 0.0));
    // supply current: idd + (255 + 16) * 12 mA / 255
    let ivdd = f.pin_i[k][0];
    assert!(close(ivdd, 1e-3 + 271.0 * 12e-3 / 255.0, 1e-3), "{ivdd}");
    // the second 24 bits came out on DOUT
    let c2 = c.clone();
    let w = analysis::tran(&c2, t, 5e-8).unwrap();
    let ups = rising_crossings(&w, "V(dout)", 2.5);
    assert_eq!(ups.len(), 24, "{}", ups.len());
    assert!(ups[0] > 1e-6 + 24.0 * 1.25e-6);
}

/// Board regression (HPM6880 DDR2 core, S15/S2/U5 LP5907-3.3 as `ldo en5`): IN on +5 V, EN
/// pulled up through 10 k, NC on a stub net, OUT loaded only by ceramic caps and a jumper to
/// a high-impedance MCU analog supply pin. The op used to be singular at OUT (a source-only pass element has
/// no conductance at zero load); enabled it regulates, disabled the output discharges.
#[test]
fn ldo_en5_unloaded_output_board_topology() {
    for (en_pull, want) in [("in", 3.3), ("0", 0.0)] {
        let op = op_v(
            &[
                ("V1", "vdc", &["in", "0"], r#"{"v":5}"#),
                ("R57", "res", &[en_pull, "en"], r#"{"r":1e4}"#),
                ("U5", "ldo", &["in", "0", "en", "nc", "out"], r#"{"vset":3.3}"#),
                ("C126", "cap", &["out", "0"], r#"{"c":4.7e-6}"#),
                ("C7", "cap", &["out", "0"], r#"{"c":1e-7}"#),
                ("R2", "jumper", &["out", "stub"], "{}"),
                ("JP2", "jumper", &["out", "stub"], "{}"),
                ("C25", "cap", &["stub", "0"], r#"{"c":1e-7}"#),
                ("RU1", "res", &["stub", "0"], r#"{"r":1e9}"#),
            ],
            &[("U5", "en5")],
        );
        assert!((v(&op, "out") - want).abs() < 5e-3, "EN via {en_pull}: {}", v(&op, "out"));
    }
}

/// Board regression (HSLink Pro S3/U10): the FB divider asks for more than dmax VIN (the
/// target-voltage DAC is unpowered at the op), so the buck sits in dropout. The duty
/// integrator used to wind up against its 1 nS leak and the op did not converge.
#[test]
fn buckic_dropout_op_converges() {
    let op = op_v(
        &[
            ("V1", "vdc", &["in", "0"], r#"{"v":5}"#),
            ("U1", "buckic", &["in", "sw", "0", "fb", "in", "bst"], "{}"),
            ("L1", "ind", &["sw", "out"], r#"{"l":2.2e-6}"#),
            ("C1", "cap", &["out", "0"], r#"{"c":44e-6}"#),
            ("R4", "res", &["out", "fb"], r#"{"r":1e5}"#),
            ("R6", "res", &["fb", "0"], r#"{"r":15.8e3}"#),
            ("R5", "res", &["fb", "0"], r#"{"r":1e5}"#),
            ("RL", "res", &["out", "0"], r#"{"r":1e5}"#),
        ],
        &[("U1", "async")],
    );
    let vo = v(&op, "out");
    assert!(vo > 0.9 * 4.75 && vo < 5.0, "{vo}");
}

/// Board regression (HPM5300 ADC EVK S6/U9 TPS7A2033 as `ldo en5`): input through a ferrite
/// and 10 ohm, output through a ferrite into an MCU analog supply (1 GOhm box pins) and caps.
#[test]
fn ldo_en5_ferrite_rc_input_board_topology() {
    let op = op_v(
        &[
            ("V1", "vdc", &["sys", "0"], r#"{"v":5}"#),
            ("L4", "ferrite", &["sys", "n74"], "{}"),
            ("R37", "res", &["n74", "in"], r#"{"r":10}"#),
            ("C35", "cap", &["in", "0"], r#"{"c":1e-5}"#),
            ("R38", "res", &["en", "in"], r#"{"r":1e4}"#),
            ("U9", "ldo", &["in", "0", "en", "nc", "out"], "{}"),
            ("C38", "cap", &["out", "0"], r#"{"c":1e-5}"#),
            ("L10", "ferrite", &["out", "vana"], "{}"),
            ("C63", "cap", &["vana", "0"], r#"{"c":4.7e-6}"#),
            ("RU", "res", &["vana", "0"], r#"{"r":1e9}"#),
        ],
        &[("U9", "en5")],
    );
    assert!((v(&op, "out") - 3.3).abs() < 5e-3, "{}", v(&op, "out"));
}

/// AG13 report: an eFuse with EN tied to VIN failed the operating point (the switch turns on
/// in the settle pass after the first solve, a big step plain Newton did not make).
#[test]
fn efuse_with_a_light_load_stays_on() {
    // 5 V into 10 kohm behind 70 mohm, 2.3 A limit, 2 ms timeout: the knee of the pass element counted as the limit
    for r in [1e3, 1e4, 1e6] {
        let c = net_var(
            &[
                ("V1", "vdc", &["in", "0"], r#"{"v":5}"#),
                ("U1", "loadsw", &["in", "out", "in", "il", "0"], r#"{"ron":0.07,"t_rise":1e-3,"k_ilim":51272,"t_flt":2e-3}"#),
                ("RI", "res", &["il", "0"], r#"{"r":22100}"#),
                ("RL", "res", &["out", "0"], &format!(r#"{{"r":{r}}}"#)),
            ],
            &[("U1", "efuse")],
        );
        let w = analysis::tran(&c, 2e-2, 2e-5).unwrap();
        assert!((wave_at(&w, "V(out)", 2e-2) - 5.0).abs() < 1e-2, "{r}: {}", wave_at(&w, "V(out)", 2e-2));
    }
}

#[test]
fn efuse_enabled_at_the_operating_point() {
    let op = op_v(
        &[
            ("V1", "vdc", &["in", "0"], r#"{"v":5}"#),
            ("U1", "loadsw", &["in", "out", "in", "il", "0"], r#"{"t_rise":1e-4}"#),
            ("RI", "res", &["il", "0"], r#"{"r":1e5}"#),
            ("RL", "res", &["out", "0"], r#"{"r":10}"#),
        ],
        &[("U1", "efuse")],
    );
    assert!((v(&op, "out") - (5.0 - 0.5 * 0.03)).abs() < 2e-3, "{}", v(&op, "out"));
    // 1 A limit (k_ilim / R_ILIM = 1e5 / 1e5) into 1 ohm
    let op = op_v(
        &[
            ("V1", "vdc", &["in", "0"], r#"{"v":5}"#),
            ("U1", "loadsw", &["in", "out", "in", "il", "0"], r#"{"t_rise":1e-4}"#),
            ("RI", "res", &["il", "0"], r#"{"r":1e5}"#),
            ("RL", "res", &["out", "0"], r#"{"r":1}"#),
        ],
        &[("U1", "efuse")],
    );
    assert!((v(&op, "out") - 1.0).abs() < 2e-2, "{}", v(&op, "out"));
}

/// `ripple` = 1: the buck switches for real in the transient (peak current mode at fsw),
/// starting from the averaged operating point; SW swings VIN .. -Vd (async) or GND (sync).
#[test]
fn buckic_ripple_switches_and_regulates() {
    for (var, diode) in [("async", true), ("sync", false)] {
        let mut parts: Vec<P> = vec![
            ("V1", "vdc", &["in", "0"], r#"{"v":12}"#),
            ("U1", "buckic", &["in", "sw", "0", "fb", "in", "bst"], r#"{"fsw":5e5,"ripple":1}"#),
            ("CB", "cap", &["bst", "sw"], r#"{"c":1e-7}"#),
            ("L1", "ind", &["sw", "out"], r#"{"l":10e-6}"#),
            ("C1", "cap", &["out", "0"], r#"{"c":47e-6}"#),
            ("RL", "res", &["out", "0"], r#"{"r":6.6}"#),
            ("R1", "res", &["out", "fb"], r#"{"r":31600}"#),
            ("R2", "res", &["fb", "0"], r#"{"r":10000}"#),
        ];
        if diode {
            parts.push(("D1", "diode", &["0", "sw"], r#"{"is":3e-5,"n":1.1}"#));
        }
        if var == "sync" {
            // sync has a PG pin
            parts[1] = ("U1", "buckic", &["in", "sw", "0", "fb", "in", "bst", "pg"], r#"{"fsw":5e5,"ripple":1}"#);
            parts.push(("RP", "res", &["pg", "in"], r#"{"r":1e5}"#));
        }
        let w = analysis::tran(&net_var(&parts, &[("U1", var)]), 4e-4, 1e-8).unwrap_or_else(|d| panic!("{d:#?}"));
        let vo = avg_between(&w, "V(out)", 3.5e-4, 4e-4);
        assert!(close(vo, 0.8 * (1.0 + 3.16), 1.5e-2), "{var}: {vo}");
        let n = rising_crossings(&w, "V(sw)", 6.0).iter().filter(|&&t| t > 3e-4).count();
        assert!((48..=52).contains(&n), "{var}: {n} pulses in 100 us");
        let lo = w.t.iter().zip(wave(&w, "V(sw)")).filter(|(t, _)| **t > 1e-4).map(|(_, v)| *v).fold(f64::MAX, f64::min);
        assert!(lo < 0.1 && lo > -0.8, "{var}: SW low {lo}");
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Stateful ext/power.rs parts at a start from rest (`ic` on a capacitor: every node at 0 V at t = 0, no operating
// point). Each must start from its rest state, not from a settled state read at the all-zero uic point.

/// LDO (fixed3) with tss = 1 ms from rest: at the all-zero point the input is 0, so no soft start has run; the first
/// transient point brings the input up and the ramp counts from there: V(OUT) = 0.66 V at 0.2 ms, 1.65 V at 0.5 ms,
/// 3.29 V at 1 ms, 3.30 V at 2 ms (a settled operating point at the all-zero point would have it at 3.3 V at t = 0).
#[test]
fn ldo_soft_start_runs_from_the_rest_start() {
    let c = net_var(
        &[
            ("V1", "vdc", &["src", "0"], r#"{"v":5}"#),
            ("R1", "res", &["src", "in"], r#"{"r":1}"#),
            ("C1", "cap", &["in", "0"], r#"{"c":1e-6,"ic":0}"#),
            ("U1", "ldo", &["in", "0", "out"], r#"{"tss":1e-3}"#),
            ("RL", "res", &["out", "0"], r#"{"r":1000}"#),
        ],
        &[("U1", "fixed3")],
    );
    let w = analysis::tran(&c, 3e-3, 1e-5).unwrap_or_else(|d| panic!("{d:#?}"));
    for (t, want, tol) in [(0.2e-3, 0.6587, 3e-2), (0.5e-3, 1.6486, 3e-2), (1e-3, 3.2939, 1e-2), (2e-3, 3.2999, 5e-3)] {
        let got = wave_at(&w, "V(out)", t);
        assert!(close(got, want, tol), "V(out) at {t}: {got}, want {want}");
    }
}

/// eFuse (loadsw:efuse) with EN tied to IN from rest, t_rise = 2.5 ms into 100 uF with ic = 0: at the all-zero point
/// EN = 0, so the switch is off; the first transient point enables it and the linear ramp runs from 0 at 2 V/ms:
/// 0.25 V at 0.125 ms, 2.5 V at 1.25 ms, 4.75 V at 2.375 ms.
#[test]
fn efuse_soft_start_runs_from_the_rest_start() {
    let c = net_var(
        &[
            ("V1", "vdc", &["in", "0"], r#"{"v":5}"#),
            ("U1", "loadsw", &["in", "out", "in", "il", "0"], r#"{"t_rise":2.5e-3,"ron":0.0282,"qod":0}"#),
            ("RI", "res", &["il", "0"], r#"{"r":1e4}"#),
            ("CO", "cap", &["out", "0"], r#"{"c":1e-4,"ic":0}"#),
            ("RL", "res", &["out", "0"], r#"{"r":50}"#),
        ],
        &[("U1", "efuse")],
    );
    let w = analysis::tran(&c, 4e-3, 2e-6).unwrap_or_else(|d| panic!("{d:#?}"));
    for (t, want) in [(0.125e-3, 0.25), (1.25e-3, 2.5), (2.375e-3, 4.75)] {
        let got = wave_at(&w, "V(out)", t);
        assert!((got - want).abs() < 0.03, "V(out) at {t}: {got}, want {want}");
    }
}

/// buckic (async) with EN tied to VIN and ss_time = 1 ms from rest (47 uF output capacitor, ic 0): at the all-zero
/// point EN = 0, so the converter is off and the soft start counts from the first transient point: 0.36 V at 0.2 ms,
/// 1.24 V at 0.5 ms, 2.79 V at 1 ms, 3.29 V at 5 ms, no overshoot above 3.3 V * 1.1.
#[test]
fn buckic_soft_start_runs_from_the_rest_start() {
    let c = net_var(
        &[
            ("V1", "vdc", &["in", "0"], r#"{"v":12}"#),
            ("U1", "buckic", &["in", "sw", "0", "fb", "in", ""], r#"{"ss_time":1e-3}"#),
            ("L1", "ind", &["sw", "out"], r#"{"l":22e-6}"#),
            ("C1", "cap", &["out", "0"], r#"{"c":47e-6,"ic":0}"#),
            ("RL", "res", &["out", "0"], r#"{"r":10}"#),
            ("R1", "res", &["out", "fb"], r#"{"r":31250}"#),
            ("R2", "res", &["fb", "0"], r#"{"r":10000}"#),
        ],
        &[("U1", "async")],
    );
    let w = analysis::tran(&c, 6e-3, 1e-5).unwrap_or_else(|d| panic!("{d:#?}"));
    let early = wave_at(&w, "V(out)", 0.2e-3);
    assert!(early < 0.8, "V(out) at 0.2 ms: {early}");
    for (t, want, tol) in [(0.5e-3, 1.244, 5e-2), (1e-3, 2.7945, 5e-2), (5e-3, 3.2929, 1e-2)] {
        let got = wave_at(&w, "V(out)", t);
        assert!(close(got, want, tol), "V(out) at {t}: {got}, want {want}");
    }
    let vmax = wave(&w, "V(out)").iter().cloned().fold(0.0, f64::max);
    assert!(vmax < 3.3 * 1.1, "overshoot {vmax}");
}

/// ws2812 from rest: at the all-zero point DIN is low, so no bit or colour is read from it; the frame logic starts
/// empty and no colour is latched without a falling edge. VDD is at 5 V after the first transient point, colour 0.
#[test]
fn ws2812_starts_with_no_colour_at_a_uic_start() {
    let c = net_var(
        &[
            ("V1", "vdc", &["vdd", "0"], r#"{"v":5}"#),
            ("C1", "cap", &["vdd", "0"], r#"{"c":1e-6,"ic":0}"#),
            ("U1", "ws2812", &["vdd", "dout", "0", "din"], "{}"),
            ("RD", "res", &["din", "0"], r#"{"r":1e5}"#),
            ("RO", "res", &["dout", "0"], r#"{"r":1e5}"#),
        ],
        &[("U1", "ws2812b")],
    );
    let w = analysis::tran(&c, 1e-3, 1e-5).unwrap_or_else(|d| panic!("{d:#?}"));
    assert!(close(wave_at(&w, "V(vdd)", 1e-3), 5.0, 1e-3), "{}", wave_at(&w, "V(vdd)", 1e-3));
    for n in ["r", "g", "b"] {
        let name = format!("@U1[{n}]");
        assert_eq!(wave_at(&w, &name, 1e-3), 0.0, "{name}");
    }
}

/// The live view starts with a switch of a few milliohm or less (a power stage's high side), off and on, with and
/// without its output discharge. No convergence aids: the web build's time budget ran out in them.
#[test]
fn loadsw_low_on_resistance_starts_in_the_live_view() {
    let plain = analysis::SimOptions { rescue: false, ..Default::default() };
    let mut bad = vec![];
    for ron in [0.1, 0.01, 0.005, 0.002, 0.001, 0.0002] {
        for (on, qod, rl) in [(0.0, 0, 50.0), (0.0, 1, 50.0), (0.0, 0, 1.0), (3.3, 0, 50.0), (3.3, 1, 1.0)] {
            let (von, p, r) = (format!(r#"{{"v":{on}}}"#), format!(r#"{{"ron":{ron},"qod":{qod}}}"#), format!(r#"{{"r":{rl}}}"#));
            let c = net_var(
                &[("V1", "vdc", &["in", "0"], r#"{"v":5}"#), ("VON", "vdc", &["on", "0"], &von), ("U1", "loadsw", &["in", "out", "on", "0"], &p), ("RL", "res", &["out", "0"], &r)],
                &[("U1", "loadsw")],
            );
            if Live::new_with(&c, &plain).is_err() {
                bad.push(format!("ron {ron} on {on} qod {qod} load {rl}"));
            }
            let want = if on > 1.0 { 5.0 * rl / (rl + ron) } else { 0.0 };
            let op = analysis::op(&c).unwrap_or_else(|d| panic!("{d:#?}"));
            assert!((v(&op, "out") - want).abs() < 1e-3, "ron {ron} on {on} qod {qod} load {rl}: {} V, not {want} V", v(&op, "out"));
        }
    }
    assert!(bad.is_empty(), "no operating point: {bad:#?}");
}
