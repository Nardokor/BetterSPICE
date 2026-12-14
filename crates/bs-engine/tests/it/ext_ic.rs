//! chip placeholders, csa, 74HC123 monostable, and the en5 LDO regression (imported boards).
use crate::common;
use bs_engine::analysis;
use bs_engine::*;
use common::*;

type P<'a> = (&'a str, &'a str, &'a [&'a str], &'a str);

fn op_of(parts: &[P], var: &[(&str, &str)]) -> OpResult {
    analysis::op(&net_var(parts, var)).unwrap_or_else(|d| panic!("{d:#?}"))
}

#[test]
fn ldo_en5_pin_order_regression() {
    // HSCanT U4: pins IN(1) GND(2) EN(3) NC(4) OUT(5), EN tied to IN = +5V, OUT = +3V3
    let op = op_of(
        &[("V1", "vdc", &["p5", "0"], r#"{"v":5}"#), ("U4", "ldo", &["p5", "0", "p5", "", "p33"], r#"{"vset":3.3}"#), ("C1", "cap", &["p33", "0"], r#"{"c":1e-6}"#), ("RL", "res", &["p33", "0"], r#"{"r":330}"#)],
        &[("U4", "en5")],
    );
    assert!(close(v(&op, "p33"), 3.3, 1e-3), "{}", v(&op, "p33"));
    // pin labels follow the variant's pin list
    let c = net_var(&[("V1", "vdc", &["p5", "0"], r#"{"v":5}"#), ("U4", "ldo", &["p5", "0", "p5", "", "p33"], "{}"), ("RL", "res", &["p33", "0"], r#"{"r":330}"#)], &[("U4", "en5")]);
    let p = c.part("U4").unwrap();
    let labels: Vec<String> = (0..5).map(|k| p.pin_label(k)).collect();
    assert_eq!(labels, vec!["U4 pin IN", "U4 pin GND", "U4 pin EN", "U4 pin NC", "U4 pin OUT"]);
}

#[test]
fn chip_placeholder_draws_idd_and_leaks() {
    // 24Cxx EEPROM: VCC -> VSS idd 1 mA; SDA pulled up 4.7 k sits at VCC (1 G leak only)
    let op = op_of(
        &[
            ("V1", "vdc", &["v", "0"], r#"{"v":3.3}"#),
            ("U1", "chip", &["0", "0", "0", "0", "sda", "scl", "0", "v"], "{}"),
            ("R1", "res", &["v", "sda"], r#"{"r":4700}"#),
            ("R2", "res", &["v", "scl"], r#"{"r":4700}"#),
        ],
        &[("U1", "eeprom")],
    );
    let k = op.part_ids.iter().position(|p| p == "U1").unwrap();
    assert!(close_rel(op.pin_i[k][7], 1e-3, 1e-3), "{}", op.pin_i[k][7]);
    assert!(v(&op, "sda") > 3.29);
    // the eeprom variant has a functional model now (chip_mem.rs): no W_NO_MODEL
    assert!(!op.diags.iter().any(|d| d.code == "W_NO_MODEL"), "{:?}", op.diags);
    // a generic chip with a pinout and an undriven output pin: no error, pin floats at 0 through the leak
    let c = net_var(
        &[("V1", "vdc", &["v", "0"], r#"{"v":3.3}"#), ("U2", "chip", &["v", "0", "o1", "o2"], r#"{"pinout":"VDD:l GND:l OUT1:r OUT2:r"}"#), ("R1", "res", &["o1", "o2"], r#"{"r":1000}"#)],
        &[("U2", "generic")],
    );
    let op = analysis::op(&c).unwrap();
    // only the clamp leakage (1 pS to VDD) against the 1 nS leak: millivolts
    assert!(v(&op, "o1").abs() < 0.01, "{}", v(&op, "o1"));
    // the generic IC box is documented behaviour (supply load, high-impedance pins), not a missing model
    assert!(!op.diags.iter().any(|d| d.code == "W_NO_MODEL"), "{:?}", op.diags);
    let k = op.part_ids.iter().position(|p| p == "U2").unwrap();
    assert!(close_rel(op.pin_i[k][0], 1e-3, 1e-3), "{}", op.pin_i[k][0]);
}

#[test]
fn reg_chip_rejects_a_bad_register_map() {
    // i2c_dev / spi_dev: regs needs register=value pairs inside the map, ro numbers or ranges, value_reg inside the map
    for (variant, params, key) in [
        ("i2c_dev", r#"{"regs":"0x00"}"#, "regs"),
        ("i2c_dev", r#"{"regs":"0x10=0x01","size":16}"#, "regs"),
        ("spi_dev", r#"{"regs":"0x80=1"}"#, "regs"),
        ("spi_dev", r#"{"ro":"0x05-0x02"}"#, "ro"),
        ("i2c_dev", r#"{"value_reg":15,"size":16}"#, "value_reg"),
    ] {
        let n = if variant == "spi_dev" { 7 } else { 6 };
        let pins: Vec<String> = (0..n).map(|k| format!("[{},0]", 10 + 2 * k)).collect();
        let j = format!(
            r#"{{"bsc":1,"name":"t","parts":[{{"id":"V1","type":"vdc","pins":[[10,0],[12,0]],"p":{{"v":3.3}}}},{{"id":"G","type":"gnd","pins":[[12,0]]}},{{"id":"U1","type":"chip","variant":"{variant}","pins":[{}],"p":{params}}}],"wires":[]}}"#,
            pins.join(",")
        );
        let r = bs_engine::load(&j);
        let d = r.err().unwrap_or_else(|| panic!("{variant} {params} loads"));
        assert!(d.iter().any(|d| d.code == "E_PARAM" && d.message.contains(key)), "{variant} {params}: {d:?}");
    }
}

#[test]
fn csa_small_signal_near_gnd() {
    // INA240A1 (gain 20, swing to GND 1 mV): 0.25 mV across the shunt reads 5 mV, not the rounded rail
    let op = op_of(
        &[
            ("V3", "vdc", &["vs", "0"], r#"{"v":3.3}"#),
            ("VB", "vdc", &["bus", "0"], r#"{"v":12}"#),
            ("VI", "vdc", &["bus", "load"], r#"{"v":0.25e-3}"#),
            ("U1", "csa", &["bus", "load", "out", "vs", "0", "0", "0"], r#"{"gain":20,"vos":0,"rail":0.001,"ib":0}"#),
            ("RO", "res", &["out", "0"], r#"{"r":1e5}"#),
        ],
        &[("U1", "hs")],
    );
    // 1 %: the smooth swing limit (corner width rail / 2 = 0.5 mV) still adds (sqrt(4^2 + 0.5^2) - 4) / 2 mV = 15 uV at 4 mV
    // above the 1 mV limit, 0.8 uV referred to the input, below the INA240's own offset (5 uV typ, 25 uV max)
    assert!(close_rel(v(&op, "out"), 5e-3, 1e-2), "{}", v(&op, "out"));
}

#[test]
fn csa_gain_and_reference() {
    // INA180-style: 50 V/V, 10 mV across the shunt -> 0.5 V (vos 100 uV -> 0.495 V)
    let op = op_of(
        &[
            ("V5", "vdc", &["vs", "0"], r#"{"v":5}"#),
            ("VB", "vdc", &["bus", "0"], r#"{"v":12}"#),
            ("RS", "res", &["bus", "load"], r#"{"r":0.01}"#),
            ("RL", "res", &["load", "0"], r#"{"r":12}"#),
            ("U1", "csa", &["bus", "load", "out", "vs", "0"], "{}"),
            ("RO", "res", &["out", "0"], r#"{"r":1e5}"#),
        ],
        &[("U1", "uni")],
    );
    let vsh = v(&op, "bus") - v(&op, "load");
    let want = 50.0 * (vsh - 100e-6);
    assert!(close(v(&op, "out"), want * 1e5 / (1e5 + 10.0), 2e-3), "{} {want}", v(&op, "out"));
    // bidirectional with REF at 2.5 V and reverse current
    let op = op_of(
        &[
            ("V5", "vdc", &["vs", "0"], r#"{"v":5}"#),
            ("VR", "vdc", &["ref", "0"], r#"{"v":2.5}"#),
            ("VI", "vdc", &["inp", "inn"], r#"{"v":-0.01}"#),
            ("VC", "vdc", &["inn", "0"], r#"{"v":3}"#),
            ("U1", "csa", &["inp", "inn", "out", "vs", "0", "ref"], r#"{"vos":0}"#),
            ("RO", "res", &["out", "0"], r#"{"r":1e5}"#),
        ],
        &[("U1", "bidir")],
    );
    assert!(close(v(&op, "out"), 2.0 * 1e5 / (1e5 + 10.0), 2e-3), "{}", v(&op, "out"));
}

/// Report 9HX8AGwmy8 (1.2.0): a vendor INA181A1 had no live-view equivalent, so its pins were left open and OUT read 0 V
/// in the live view. Its pin names and part name now make it the csa block (bidir, gain 20). Reference: the TI vendor
/// model in ngspice gives 3.500446 V here (REF 2.5 V, 50 mV across the inputs at 2 V common mode, 100 kOhm load).
#[test]
fn vendor_ina181_runs_live_as_a_current_sense_amp() {
    let c = net(&[
        ("VCC", "vdc", &["vcc", "0"], r#"{"v":5}"#),
        ("VR", "vdc", &["ref", "0"], r#"{"v":2.5}"#),
        ("VC", "vdc", &["inn", "0"], r#"{"v":2}"#),
        ("VD", "vdc", &["inp", "inn"], r#"{"v":0.05}"#),
        ("X1", "subckt", &["inp", "inn", "vcc", "0", "ref", "out"], r#"{"pinout":"INP:l INN:l VCC:t GND:b REF:l OUT:r","model":"INA181A1","lib":"ti-pspice/SBOMAD3/ina181a1.lib"}"#),
        ("RL", "res", &["out", "0"], r#"{"r":1e5}"#),
    ]);
    let op = analysis::op(&c).unwrap_or_else(|d| panic!("{d:#?}"));
    let out = v(&op, "out");
    assert!((out - 3.500446).abs() < 5e-3, "V(out) {out} V, vendor model in ngspice 3.500446 V");
}

#[test]
fn hc123_pulse_width_from_external_rc() {
    // 1nA falling at 10 us with 1B, 1nCLR high: Q high for ~ R C ln(1 / (1 - 0.362)) = 0.45 R C
    let pins = ["1nA", "1B", "1nCLR", "1nQ", "2Q", "2CEXT", "2REXT", "GND", "2nA", "2B", "2nCLR", "2nQ", "1Q", "1CEXT", "1REXT", "VCC"];
    let nets: Vec<String> = pins
        .iter()
        .map(|p| match *p {
            "GND" => "0".to_string(),
            "VCC" | "1B" | "1nCLR" | "2nCLR" | "2B" => "vcc".to_string(),
            "2nA" => "vcc".to_string(),
            _ => p.to_lowercase(),
        })
        .collect();
    let pr: Vec<&str> = nets.iter().map(|s| s.as_str()).collect();
    let c = net_var(
        &[
            ("V1", "vdc", &["vcc", "0"], r#"{"v":5}"#),
            ("VA", "vpulse", &["1na", "0"], r#"{"v1":5,"v2":0,"delay":1e-5,"rise":1e-8,"fall":1e-8,"width":1e-6,"period":1}"#),
            ("U1", "logic", &pr, "{}"),
            ("RX", "res", &["vcc", "1rext"], r#"{"r":10000}"#),
            ("CX", "cap", &["1rext", "1cext"], r#"{"c":10e-9}"#),
            ("RQ", "res", &["1q", "0"], r#"{"r":1e5}"#),
            ("C2", "cap", &["2rext", "2cext"], r#"{"c":1e-9}"#),
            ("R2", "res", &["vcc", "2rext"], r#"{"r":10000}"#),
        ],
        &[("U1", "123")],
    );
    let w = analysis::tran(&c, 1e-4, 2e-7).unwrap();
    let up = rising_crossings(&w, "V(1q)", 2.5);
    let s = wave(&w, "V(1q)");
    let kf = (1..s.len()).find(|&k| w.t[k] > up[0] && s[k - 1] > 2.5 && s[k] <= 2.5).expect("pulse ends");
    let width = w.t[kf] - up[0];
    let want = 10e3 * 10e-9 * (1.0f64 / (1.0 - 0.362)).ln();
    assert!((width / want - 1.0).abs() < 0.05, "{width} {want}");
}

/// audit-ext EXT-06: a current-sense amp on a bus above its common-mode rating warns (vcm_max did nothing).
#[test]
fn csa_warns_above_vcm_max() {
    let run = |vbus: f64| {
        let vb = format!(r#"{{"v":{vbus}}}"#);
        let c = net_var(
            &[
                ("V5", "vdc", &["vs", "0"], r#"{"v":5}"#),
                ("VB", "vdc", &["bus", "0"], &vb),
                ("RS", "res", &["bus", "load"], r#"{"r":0.01}"#),
                ("RL", "res", &["load", "0"], r#"{"r":100}"#),
                ("U1", "csa", &["bus", "load", "out", "vs", "0"], "{}"),
                ("RO", "res", &["out", "0"], r#"{"r":1e5}"#),
            ],
            &[("U1", "uni")],
        );
        analysis::tran(&c, 1e-4, 1e-6).unwrap().diags
    };
    assert!(run(36.0).iter().any(|d| d.code == "W_RATING" && d.message.contains("vcm_max")));
    assert!(!run(24.0).iter().any(|d| d.code == "W_RATING"));
}
