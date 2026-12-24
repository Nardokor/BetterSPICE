use crate::common;
use bs_engine::analysis;
use bs_engine::*;
use common::*;

#[test]
fn opamp_inverting_gain() {
    let c = net(&[
        ("VCC", "vdc", &["vp", "0"], r#"{"v":12}"#),
        ("VEE", "vdc", &["vn", "0"], r#"{"v":-12}"#),
        ("VIN", "vdc", &["in", "0"], r#"{"v":0.5}"#),
        ("R1", "res", &["in", "m"], r#"{"r":1000}"#),
        ("R2", "res", &["m", "out"], r#"{"r":10000}"#),
        ("U1", "opamp", &["0", "m", "out", "vp", "vn"], "{}"),
    ]);
    let op = analysis::op(&c).unwrap();
    assert!((v(&op, "out") + 5.0).abs() < 2e-3, "{}", v(&op, "out"));
}

#[test]
fn opamp_rails_and_three_pin() {
    let c = net(&[
        ("VCC", "vdc", &["vp", "0"], r#"{"v":5}"#),
        ("VIN", "vdc", &["in", "0"], r#"{"v":1}"#),
        ("U1", "opamp", &["in", "0", "out", "vp", "0"], r#"{"rail":0.2}"#),
        ("RL", "res", &["out", "0"], r#"{"r":10000}"#),
    ]);
    let op = analysis::op(&c).unwrap();
    let vo = v(&op, "out");
    assert!(vo > 4.6 && vo <= 4.81, "{vo}");
    let c = net(&[("VIN", "vdc", &["in", "0"], r#"{"v":2}"#), ("U1", "opamp", &["in", "out", "out"], "{}"), ("RL", "res", &["out", "0"], "{}")]);
    let op = analysis::op(&c).unwrap();
    assert!((v(&op, "out") - 2.0).abs() < 1e-3);
}

#[test]
fn opamp_rail_to_rail_buffer_near_gnd() {
    // single 5 V supply, rail 0: a follower of 8 mV must give 8 mV (was ~26 mV with the 100 mV soft clamp)
    for vin in [0.008, 0.002] {
        let c = net(&[
            ("VCC", "vdc", &["vp", "0"], r#"{"v":5}"#),
            ("VIN", "vdc", &["in", "0"], &format!(r#"{{"v":{vin}}}"#)),
            ("U1", "opamp", &["in", "out", "out", "vp", "0"], r#"{"gain":1.97e6,"rail":0}"#),
            ("RL", "res", &["out", "0"], r#"{"r":200000}"#),
        ]);
        let op = analysis::op(&c).unwrap();
        let vo = v(&op, "out");
        assert!((vo - vin).abs() < 0.5e-3, "vin {vin}: {vo}");
    }
}

#[test]
fn opamp_gbw_and_slew() {
    let c = net(&[
        ("VCC", "vdc", &["vp", "0"], r#"{"v":15}"#),
        ("VEE", "vdc", &["vn", "0"], r#"{"v":-15}"#),
        ("VIN", "vsin", &["in", "0"], r#"{"amp":0.1,"freq":1000}"#),
        ("U1", "opamp", &["in", "out", "out", "vp", "vn"], r#"{"gbw":1e6,"slew":1e6}"#),
        ("RL", "res", &["out", "0"], r#"{"r":10000}"#),
    ]);
    let r = analysis::ac(&c, "VIN", 1e6, 1e6, 1).unwrap();
    let db = r.get("V(out)").unwrap().mag_db[0];
    assert!((db + 3.0).abs() < 0.3, "{db}");
    let c = net(&[
        ("VCC", "vdc", &["vp", "0"], r#"{"v":15}"#),
        ("VEE", "vdc", &["vn", "0"], r#"{"v":-15}"#),
        ("VIN", "vpulse", &["in", "0"], r#"{"v1":-5,"v2":5,"delay":1e-6,"rise":1e-9,"width":50e-6,"period":100e-6}"#),
        ("U1", "opamp", &["in", "out", "out", "vp", "vn"], r#"{"gbw":10e6,"slew":1e6}"#),
        ("RL", "res", &["out", "0"], r#"{"r":10000}"#),
    ]);
    let w = analysis::tran(&c, 30e-6, 1e-7).unwrap();
    let t0 = rising_crossings(&w, "V(out)", -4.0)[0];
    let t1 = rising_crossings(&w, "V(out)", 4.0)[0];
    let sr = 8.0 / (t1 - t0);
    assert!((sr - 1e6).abs() < 0.1e6, "slew {sr}");
}

#[test]
fn opamp_shutdown() {
    let c = net_var(
        &[
            ("VCC", "vdc", &["vp", "0"], r#"{"v":5}"#),
            ("VIN", "vdc", &["in", "0"], r#"{"v":2}"#),
            ("U1", "opamp", &["in", "out", "out", "vp", "0", "0"], "{}"),
            ("RL", "res", &["out", "0"], r#"{"r":1000}"#),
        ],
        &[("U1", "sd")],
    );
    let op = analysis::op(&c).unwrap();
    assert!(v(&op, "out").abs() < 1e-3, "{}", v(&op, "out"));
}

#[test]
fn comparator_with_hysteresis() {
    let c = net(&[
        ("VCC", "vdc", &["vp", "0"], r#"{"v":5}"#),
        ("VIN", "vsin", &["in", "0"], r#"{"amp":1,"freq":1000}"#),
        ("U1", "comparator", &["in", "0", "out", "vp", "0"], r#"{"hyst":0.2,"tpd":1e-7}"#),
        ("RL", "res", &["out", "0"], r#"{"r":10000}"#),
    ]);
    let w = analysis::tran(&c, 2e-3, 1e-6).unwrap();
    let ups = rising_crossings(&w, "V(out)", 2.5);
    let exp = (0.1f64).asin() / (2.0 * std::f64::consts::PI * 1000.0);
    assert!((ups[0] - exp).abs() < 0.5e-6, "{} vs {exp}", ups[0]);
    assert_eq!(ups.len(), 2);
}

#[test]
fn vref_and_shunt() {
    let c = net(&[("U1", "vref", &["out", "0"], r#"{"v":2.5,"rout":0.1}"#), ("RL", "res", &["out", "0"], r#"{"r":250}"#)]);
    let op = analysis::op(&c).unwrap();
    assert!((v(&op, "out") - 2.5 * 250.0 / 250.1).abs() < 1e-9);
    let c = net_var(
        &[
            ("V1", "vdc", &["in", "0"], r#"{"v":12}"#),
            ("R1", "res", &["in", "k"], r#"{"r":1000}"#),
            ("RA", "res", &["k", "r"], r#"{"r":10000}"#),
            ("RB", "res", &["r", "0"], r#"{"r":10000}"#),
            ("U1", "vref", &["k", "0", "r"], r#"{"v":2.5}"#),
        ],
        &[("U1", "shunt")],
    );
    let op = analysis::op(&c).unwrap();
    assert!((v(&op, "k") - 5.0).abs() < 0.02, "{}", v(&op, "k"));
}

#[test]
fn ldo_regulates_and_drops_out() {
    let mk = |vin: f64| {
        let p = format!(r#"{{"v":{vin}}}"#);
        net(&[
            ("V1", "vdc", &["in", "0"], &p),
            ("U1", "reg", &["in", "out", "0"], r#"{"kind":"ldo","vset":5,"vdo":0.3,"rout":0.05}"#),
            ("RL", "res", &["out", "0"], r#"{"r":50}"#),
        ])
    };
    let op = analysis::op(&mk(12.0)).unwrap();
    let vo = v(&op, "out");
    assert!((vo - 5.0 * 50.0 / 50.05).abs() < 2e-3, "{vo}");
    let iin = -op.pin_i[op.part_ids.iter().position(|p| p == "V1").unwrap()][0];
    assert!((iin - (vo / 50.0 + 1e-3)).abs() < 1e-4, "{iin}");
    let op = analysis::op(&mk(4.0)).unwrap();
    assert!((v(&op, "out") - 3.7).abs() < 0.05, "{}", v(&op, "out"));
}

#[test]
fn buck_averaged_power_balance() {
    let c = net(&[
        ("V1", "vdc", &["in", "0"], r#"{"v":12}"#),
        ("U1", "reg", &["in", "out", "0"], r#"{"kind":"buck","vset":5,"eff":0.9}"#),
        ("RL", "res", &["out", "0"], r#"{"r":5}"#),
    ]);
    let op = analysis::op(&c).unwrap();
    let vo = v(&op, "out");
    assert!((vo - 5.0).abs() < 0.1, "{vo}");
    let iin = -op.pin_i[op.part_ids.iter().position(|p| p == "V1").unwrap()][0];
    let pout = vo * vo / 5.0;
    assert!((12.0 * iin - (pout / 0.9 + 12e-3)).abs() < 0.02, "pin {}", 12.0 * iin);
}

#[test]
fn timer555_astable_frequency() {
    let c = net(&[
        ("VCC", "vdc", &["vcc", "0"], r#"{"v":9}"#),
        ("RA", "res", &["vcc", "dis"], r#"{"r":1000}"#),
        ("RB", "res", &["dis", "thr"], r#"{"r":10000}"#),
        ("C1", "cap", &["thr", "0"], r#"{"c":1e-7}"#),
        ("CC", "cap", &["ctrl", "0"], r#"{"c":1e-8}"#),
        ("RL", "res", &["out", "0"], r#"{"r":10000}"#),
        ("U1", "timer555", &["0", "thr", "out", "vcc", "ctrl", "thr", "dis", "vcc"], "{}"),
    ]);
    let w = analysis::tran(&c, 20e-3, 2e-6).unwrap();
    let ups = rising_crossings(&w, "V(out)", 3.0);
    assert!(ups.len() >= 4, "{ups:?}");
    let per = (ups[ups.len() - 1] - ups[1]) / (ups.len() - 2) as f64;
    let f = 1.0 / per;
    let exp = 1.0 / (0.693 * (1000.0 + 2.0 * 10000.0) * 1e-7);
    assert!((f - exp).abs() / exp < 0.03, "{f} vs {exp}");
}

#[test]
fn logic_gates_truth_table() {
    for (ty, a, b, want) in [
        ("and", 1, 1, 1),
        ("and", 1, 0, 0),
        ("or", 0, 0, 0),
        ("or", 0, 1, 1),
        ("nand", 1, 1, 0),
        ("nor", 0, 0, 1),
        ("xor", 1, 0, 1),
        ("xor", 1, 1, 0),
    ] {
        let pa = format!(r#"{{"v":{}}}"#, a * 5);
        let pb = format!(r#"{{"v":{}}}"#, b * 5);
        let c = net(&[
            ("VA", "vdc", &["a", "0"], &pa),
            ("VB", "vdc", &["b", "0"], &pb),
            ("U1", ty, &["a", "b", "out"], "{}"),
            ("RL", "res", &["out", "0"], r#"{"r":1e6}"#),
        ]);
        let op = analysis::op(&c).unwrap();
        let vo = v(&op, "out");
        assert!((vo - 5.0 * want as f64).abs() < 0.01, "{ty} {a} {b}: {vo}");
    }
    let c = net(&[("VA", "vdc", &["a", "0"], r#"{"v":0}"#), ("U1", "not", &["a", "out"], "{}"), ("RL", "res", &["out", "0"], r#"{"r":1e6}"#)]);
    assert!((v(&analysis::op(&c).unwrap(), "out") - 5.0).abs() < 0.01);
}

#[test]
fn dff_divides_clock_and_counter_counts() {
    let c = net(&[
        ("CK", "vpulse", &["clk", "0"], r#"{"v1":0,"v2":5,"delay":1e-6,"rise":1e-8,"fall":1e-8,"width":5e-6,"period":10e-6}"#),
        ("U1", "dff", &["qn", "clk", "q", "qn"], "{}"),
        ("U2", "counter4", &["clk", "c0", "c1", "c2", "c3"], "{}"),
        ("R1", "res", &["q", "0"], r#"{"r":1e6}"#),
        ("R2", "res", &["c3", "0"], r#"{"r":1e6}"#),
        ("R3", "res", &["c0", "0"], r#"{"r":1e6}"#),
        ("R4", "res", &["c1", "0"], r#"{"r":1e6}"#),
        ("R5", "res", &["c2", "0"], r#"{"r":1e6}"#),
    ]);
    let w = analysis::tran(&c, 101e-6, 1e-7).unwrap();
    let q_ups = rising_crossings(&w, "V(q)", 2.5);
    assert_eq!(q_ups.len(), 5, "{q_ups:?}");
    assert!((q_ups[1] - q_ups[0] - 20e-6).abs() < 0.1e-6);
    let c3 = rising_crossings(&w, "V(c3)", 2.5);
    assert!((c3[0] - 71e-6).abs() < 0.2e-6, "{c3:?}");
}

#[test]
fn pwmgen_duty() {
    let c = net(&[
        ("VC", "vdc", &["c", "0"], r#"{"v":0.3}"#),
        ("U1", "pwmgen", &["c", "out", "0"], r#"{"freq":1e5,"vhi":5,"rout":1}"#),
        ("RL", "res", &["out", "0"], r#"{"r":1000}"#),
        ("RC", "res", &["c", "0"], r#"{"r":1e6}"#),
    ]);
    let w = analysis::tran(&c, 100e-6, 1e-6).unwrap();
    let avg = avg_between(&w, "V(out)", 20e-6, 100e-6);
    assert!((avg - 5.0 * 0.3 * 1000.0 / 1001.0).abs() < 0.03, "{avg}");
    let ups = rising_crossings(&w, "V(out)", 2.5);
    assert!((ups[2] - ups[1] - 10e-6).abs() < 1e-8);
}

fn ctrl_buck(code: &str) -> String {
    let code_json = serde_json::to_string(code).unwrap();
    format!(
        r#"{{"bsc":1,"name":"Digital PI buck","parts":[
        {{"id":"VIN","type":"vdc","pins":[[0,0],[0,10]],"p":{{"v":12}}}},
        {{"id":"M1","type":"vswitch","pins":[[0,0],[10,0],[2,4],[2,10]],"p":{{"von":2,"voff":1,"ron":0.05,"roff":1e6}}}},
        {{"id":"D1","type":"diode","pins":[[10,10],[10,0]],"p":{{"is":1e-9,"n":1.2}}}},
        {{"id":"L1","type":"ind","pins":[[10,0],[20,0]],"p":{{"l":47e-6,"dcr":0.05}}}},
        {{"id":"C1","type":"cap","pins":[[20,0],[20,10]],"p":{{"c":100e-6}}}},
        {{"id":"RL","type":"res","pins":[[24,0],[24,10]],"p":{{"r":5}}}},
        {{"id":"RA","type":"res","pins":[[28,0],[28,5]],"p":{{"r":50000}}}},
        {{"id":"RB","type":"res","pins":[[28,5],[28,10]],"p":{{"r":10000}}}},
        {{"id":"U3","type":"ctrl","pins":[[30,5],[31,5],[2,4],[3,4],[32,10]],"p":{{"inputs":2,"outputs":2,"fs":20000,"bits":12,"vref":3.3,"vhi":5,"code":{code_json}}}}},
        {{"id":"RD","type":"res","pins":[[3,4],[3,10]],"p":{{"r":10000}}}},
        {{"id":"GND","type":"gnd","pins":[[0,10]]}}],
        "wires":[[0,10,2,10],[2,10,3,10],[3,10,10,10],[10,10,20,10],[20,10,24,10],[24,10,28,10],[28,10,31,10],[31,10,32,10],[20,0,24,0],[24,0,28,0],[28,5,30,5],[31,5,31,10]]}}"#
    )
}

#[test]
fn ctrl_digital_pi_holds_buck_at_5v() {
    let code = "fn init(s) { s.integ = 0.3; }
fn step(s, t, ain) {
    let err = 5.0 - ain[0] * 6.0;
    s.integ = clamp(s.integ + 0.004 * err, 0.0, 0.95);
    let d = clamp(s.integ + 0.02 * err, 0.0, 0.95);
    pwm(0, 100e3, d);
    dout(1, err > 0.5);
}";
    let c = load(&ctrl_buck(code)).unwrap_or_else(|d| panic!("{d:#?}"));
    let w = analysis::tran(&c, 6e-3, 1e-6).unwrap_or_else(|d| panic!("{d:#?}"));
    let name = format!("V({})", c.nets[c.net_at([20, 0]).unwrap()].name);
    let avg = avg_between(&w, &name, 4e-3, 6e-3);
    assert!((avg - 5.0).abs() < 0.1, "vout avg {avg}");
}

#[test]
fn ctrl_script_typo_is_e_script() {
    let code = "fn step(s, t, ain) {\n    let err = 5.0 - ain[0];\n    pwm(0, 1e5, erro);\n}";
    let d = match load(&ctrl_buck(code)) {
        Err(d) => d,
        Ok(c) => analysis::op(&c).unwrap_err(),
    };
    let x = d.iter().find(|x| x.code == codes::E_SCRIPT).unwrap_or_else(|| panic!("{d:#?}"));
    assert!(x.message.starts_with("U3 line 3 col"), "{}", x.message);
    assert!(x.message.contains("erro"), "{}", x.message);
    assert_eq!(x.parts, vec!["U3"]);
}

#[test]
fn ctrl_endless_loop_is_e_script() {
    let code = "fn step(s, t, ain) { let i = 0; loop { i += 1; } }";
    let c = load(&ctrl_buck(code)).unwrap();
    let d = analysis::tran(&c, 1e-4, 1e-6).unwrap_err();
    let x = d.iter().find(|x| x.code == codes::E_SCRIPT).unwrap_or_else(|| panic!("{d:#?}"));
    assert!(x.message.contains("exceeded 100 000 operations"), "{}", x.message);
}

/// The supply current of a regulator, an op-amp, a comparator and a 555 is `iq` plus what the output sources. Every one of them drew
/// 0.5 uA too little, so an LDO of 0.4 uA gave current back to its supply.
#[test]
fn a_supply_current_is_iq_and_the_whole_output_current() {
    let supply = |u: (&str, &str, &[&str], &str)| {
        let c = net(&[("VIN", "vdc", &["in", "0"], r#"{"v":5}"#), ("VP", "vdc", &["p", "0"], r#"{"v":2}"#), u, ("RL", "res", &["out", "0"], r#"{"r":500}"#)]);
        let op = analysis::op(&c).unwrap();
        -op.pin_i[op.part_ids.iter().position(|p| p == "VIN").unwrap()][0] - v(&op, "out") / 500.0
    };
    for iq in [4e-7, 3e-6] {
        let got = supply(("U1", "reg", &["in", "out", "0"], &format!(r#"{{"kind":"ldo","vset":3,"iq":{iq:e}}}"#)));
        assert!((got / iq - 1.0).abs() < 0.02, "ldo {iq:e}: {got:e}");
    }
    let got = supply(("U1", "opamp", &["p", "out", "out", "in", "0"], r#"{"iq":1e-6}"#));
    assert!((got / 1e-6 - 1.0).abs() < 0.02, "op-amp {got:e}");
}
