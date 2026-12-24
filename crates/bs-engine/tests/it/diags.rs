use crate::common;
use bs_engine::analysis::{self, SimOptions};
use bs_engine::*;
use common::*;

fn err(r: Result<Circuit, Vec<Diag>>) -> Vec<Diag> {
    match r {
        Ok(c) => c.diags,
        Err(d) => d,
    }
}

fn find<'a>(d: &'a [Diag], code: &str) -> &'a Diag {
    d.iter().find(|x| x.code == code).unwrap_or_else(|| panic!("no {code} in {d:#?}"))
}

#[test]
fn no_ground() {
    let d = err(load(&read("no_ground.bsc")));
    let x = find(&d, codes::E_NO_GROUND);
    assert_eq!(x.message, "The circuit has no ground.");
    assert_eq!(x.parts, vec!["V1"]);
}

#[test]
fn floating_net_names_net_and_parts() {
    let d = err(load(&read("floating_cap.bsc")));
    let x = find(&d, codes::E_FLOATING_NET);
    assert!(x.is_error());
    assert!(x.message.contains("C1 pin 2") && x.message.contains("C2 pin 1"), "{}", x.message);
    assert!(x.message.ends_with("has no DC path to ground."), "{}", x.message);
    assert!(x.parts.contains(&"C1".to_string()) && x.parts.contains(&"C2".to_string()));
    assert!(x.fix.contains("C1") || x.fix.contains("C2"), "{}", x.fix);
}

#[test]
fn floating_mos_gate() {
    let d = err(net_unchecked(&[
        ("V1", "vdc", &["vdd", "0"], r#"{"v":5}"#),
        ("R1", "res", &["vdd", "d"], "{}"),
        ("M1", "nmos", &["d", "g", "0"], "{}"),
        ("C1", "cap", &["g", "0"], "{}"),
    ]));
    let x = find(&d, codes::E_FLOATING_NET);
    assert!(x.message.contains("M1 pin g"), "{}", x.message);
}

#[test]
fn unconnected_pin_warning() {
    let c = net_unchecked(&[("V1", "vdc", &["a", "0"], "{}"), ("R1", "res", &["a", ""], "{}")]).unwrap();
    let x = find(&c.diags, codes::E_UNCONNECTED_PIN);
    assert_eq!(x.severity, Severity::Warning);
    assert_eq!(x.message, "R1 pin 2 is not connected to anything.");
}

#[test]
fn vsrc_loop() {
    let d = err(net_unchecked(&[
        ("V1", "vdc", &["a", "0"], r#"{"v":5}"#),
        ("V2", "vdc", &["a", "0"], r#"{"v":3}"#),
        ("R1", "res", &["a", "0"], "{}"),
    ]));
    let x = find(&d, codes::E_VSRC_LOOP);
    assert!(x.message.starts_with("V1 and V2 form a loop"), "{}", x.message);
    assert_eq!(x.parts, vec!["V1", "V2"]);
}

#[test]
fn vsrc_inductor_loop() {
    let d = err(net_unchecked(&[("V1", "vdc", &["a", "0"], "{}"), ("L1", "ind", &["a", "0"], "{}")]));
    let x = find(&d, codes::E_VSRC_LOOP);
    assert!(x.message.contains("V1") && x.message.contains("L1"));
}

#[test]
fn vsrc_short() {
    let d = err(net_unchecked(&[("V1", "vdc", &["a", "a"], "{}"), ("R1", "res", &["a", "0"], "{}")]));
    let x = find(&d, codes::E_VSRC_SHORT);
    assert_eq!(x.message, "V1 is shorted: V1 pin + and V1 pin - are both on net a.");
}

#[test]
fn isrc_open() {
    let d = err(net_unchecked(&[("I1", "idc", &["a", "0"], "{}"), ("C1", "cap", &["a", "0"], "{}")]));
    let x = find(&d, codes::E_ISRC_OPEN);
    assert!(x.message.starts_with("I1 has no DC path for its current"), "{}", x.message);
    assert!(x.message.contains("C1 pin 1"), "{}", x.message);
    assert!(!d.iter().any(|y| y.code == codes::E_FLOATING_NET), "{d:#?}");
}

/// A package with a current source at an open output pin: its own resistor there is the path, without it the pin is open.
#[test]
fn isrc_open_in_a_package() {
    let of = |resistor: &str| {
        let equiv = format!(
            r#"{{"type":"multi","nodes":0,"p":{{}},"units":[{{"type":"bsrc","p":{{"out":"i","expr":"0.001"}},"pins":[1,0]}},{{"type":"res","p":{{"r":1000}},"pins":[2,1]}}{resistor}]}}"#
        );
        let p = format!(r#"{{"model":"X","modelId":"x","pinout":"OUT:l GND:l IN:l","equiv":{equiv}}}"#);
        err(net_unchecked(&[("U1", "subckt", &["o", "0", "a"], &p), ("V1", "vdc", &["a", "0"], r#"{"v":5}"#)]))
    };
    let with = of(r#",{"type":"res","p":{"r":1000},"pins":[0,1]}"#);
    assert!(!with.iter().any(|d| d.is_error()), "{with:#?}");
    assert!(find(&of(""), codes::E_ISRC_OPEN).message.contains("U1"));
}

#[test]
fn param_out_of_range() {
    let d = err(net_unchecked(&[("V1", "vdc", &["a", "0"], "{}"), ("R1", "res", &["a", "0"], r#"{"r":-5}"#)]));
    let x = find(&d, codes::E_PARAM);
    assert_eq!(x.message, "R1 parameter r = -5 is out of range. Allowed values: > 0.");
    assert_eq!(x.parts, vec!["R1"]);
}

#[test]
fn param_not_a_number() {
    let d = err(net_unchecked(&[("V1", "vdc", &["a", "0"], "{}"), ("C1", "cap", &["a", "0"], r#"{"c":"big"}"#)]));
    let x = find(&d, codes::E_PARAM);
    assert!(x.message.starts_with("C1 parameter c = \"big\" is not a number"), "{}", x.message);
}

#[test]
fn model_unknown_type_and_pin_count() {
    let d = err(net_unchecked(&[("V1", "vdc", &["a", "0"], "{}"), ("X1", "flux_capacitor", &["a", "0"], "{}")]));
    let x = find(&d, codes::E_MODEL);
    assert!(x.message.contains("X1") && x.message.contains("flux_capacitor"));
    let d = err(net_unchecked(&[("V1", "vdc", &["a", "0"], "{}"), ("R1", "res", &["a", "0", "b"], "{}")]));
    let x = find(&d, codes::E_MODEL);
    assert_eq!(x.message, "R1 (res) has 3 pins. This type needs 2.");
}

#[test]
fn singular_names_branch() {
    // bypass the pre-checks to reach the matrix
    let json = r#"{"bsc":1,"parts":[
        {"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":5}},
        {"id":"V2","type":"vdc","pins":[[2,0],[2,4]],"p":{"v":3}},
        {"id":"R1","type":"res","pins":[[4,0],[4,4]]},
        {"id":"G","type":"gnd","pins":[[0,4]]}],
        "wires":[[0,0,2,0],[2,0,4,0],[0,4,2,4],[2,4,4,4]]}"#;
    let c = parse(json).unwrap();
    let mut e = bs_engine::engine::Engine::new(&c).unwrap();
    let d = e.op().unwrap_err();
    // the singular branch is named as the loop it closes
    assert_eq!(d.code, codes::E_VSRC_LOOP, "{}", d.message);
    assert!(d.message.starts_with("V2 and V1 form a loop") || d.message.starts_with("V1 and V2 form a loop"), "{}", d.message);
}

#[test]
fn newton_failure_names_device() {
    let c = net(&[("V1", "vdc", &["in", "0"], r#"{"v":5}"#), ("R1", "res", &["in", "a"], r#"{"r":10}"#), ("D1", "diode", &["a", "0"], "{}")]);
    let o = SimOptions { itl_dc: 2, rescue: false, ..SimOptions::default() };
    let d = analysis::op_with(&c, &o).unwrap_err();
    let x = find(&d, codes::E_NEWTON);
    assert!(x.message.contains("D1"), "{}", x.message);
    assert!(x.parts.contains(&"D1".to_string()));
    assert!(x.fix.contains("D1"));
}

#[test]
fn timestep_failure_names_device() {
    let c = net(&[
        ("V1", "vpulse", &["in", "0"], r#"{"v1":0,"v2":5,"rise":1e-6,"width":1e-3,"period":2e-3}"#),
        ("R1", "res", &["in", "a"], r#"{"r":10}"#),
        ("D1", "diode", &["a", "0"], "{}"),
    ]);
    let o = SimOptions { itl_tran: 1, rescue: false, ..SimOptions::default() };
    let d = analysis::tran_with(&c, 1e-3, 1e-5, &o).unwrap_err();
    let x = find(&d, codes::E_TIMESTEP);
    assert!(x.message.contains("D1"), "{}", x.message);
    assert!(x.time.is_some());
}

#[test]
fn vdmos_accepts_ngspice_resistances() {
    // IRLZ44N catalog card: RD < 0 means no drain resistor in ngspice VDMOS; RS/RG <= 0 likewise
    let card = r#"{"vdmos":1,"vto":2.13,"kp":681.267,"ksubthres":0.1,"rd":-0.0041,"rs":0.02356,"rg":21.086,"rb":0.0076,
        "is":9.69e-13,"cjo":2.72e-10,"tt":8.141e-08,"cgs":1.57e-09,"cgdmin":1e-10,"cgdmax":3.5e-09}"#;
    let c = net(&[
        ("V1", "vdc", &["vdd", "0"], r#"{"v":12}"#),
        ("V2", "vdc", &["g", "0"], r#"{"v":5}"#),
        ("R1", "res", &["vdd", "d"], r#"{"r":1}"#),
        ("M1", "nmos", &["d", "g", "0"], card),
    ]);
    let op = analysis::op(&c).unwrap();
    // ngspice 0.282699 V (no drain' node)
    let vd = v(&op, "d");
    assert!(close(vd, 0.282699, 1e-3), "V(d) = {vd}");
    let card = r#"{"vdmos":1,"vto":-1.2,"kp":0.075,"rd":7.9,"rs":-2,"rg":-0.27}"#;
    assert!(net_unchecked(&[("V1", "vdc", &["d", "0"], "{}"), ("M1", "nmos", &["d", "d", "0"], card)]).is_ok());
    // level 1-3: a negative RD is still a negative resistor, so it stays an error
    let d = err(net_unchecked(&[("V1", "vdc", &["d", "0"], "{}"), ("M1", "nmos", &["d", "d", "0"], r#"{"rd":-1}"#)]));
    find(&d, codes::E_PARAM);
}

#[test]
fn bjt_accepts_ngspice_clamped_junction_params() {
    // MJE/MJC >= 1 and FC >= 1 are clamped (0.999 / 0.9999) and VAR = 0 is no Early effect, as in ngspice
    let card = r#"{"is":1e-15,"bf":100,"vaf":0,"var":0,"cje":2e-12,"mje":2.19,"cjc":1e-12,"mjc":1.44,"fc":5,"tf":3e-10}"#;
    let c = net(&[
        ("V1", "vdc", &["vcc", "0"], r#"{"v":5}"#),
        ("V2", "vpulse", &["in", "0"], r#"{"v1":0,"v2":5,"rise":1e-8,"fall":1e-8,"width":5e-7,"period":1e-6}"#),
        ("RB", "res", &["in", "b"], r#"{"r":10000}"#),
        ("RC", "res", &["vcc", "c"], r#"{"r":1000}"#),
        ("Q1", "npn", &["c", "b", "0"], card),
    ]);
    let w = analysis::tran(&c, 2e-6, 1e-9).unwrap();
    assert!(wave(&w, "V(c)").iter().all(|x| x.is_finite()), "non-finite V(c)");
    // the clamped B-E cap (~1e4 CJE near FC*VJE) holds the base at 0.75 V; ngspice: V(b) 0.75088, V(c) 0.9461
    for t in [4e-7, 9e-7] {
        let (vb, vc) = (wave_at(&w, "V(b)", t), wave_at(&w, "V(c)", t));
        assert!(close(vb, 0.75088, 1e-3) && close(vc, 0.9461, 0.01), "t {t}: V(b) {vb}, V(c) {vc}");
    }
}

#[test]
fn a_part_with_a_wire_across_it_is_reported() {
    // a wire (6,0)-(10,0) lies across R2: both its pins are on one net
    let doc = r#"{ "bsc": 1, "name": "shorted resistor",
      "parts": [
        { "id": "V1", "type": "vdc", "pins": [[0, 0], [0, 6]], "p": { "v": 5 } },
        { "id": "R1", "type": "res", "pins": [[0, 0], [4, 0]], "p": { "r": 1000 } },
        { "id": "R2", "type": "res", "pins": [[6, 0], [10, 0]], "p": { "r": 1000 } },
        { "id": "R3", "type": "res", "pins": [[12, 0], [12, 6]], "p": { "r": 1000 } },
        { "id": "GND", "type": "gnd", "pins": [[0, 6]] } ],
      "wires": [[4, 0, 6, 0], [6, 0, 10, 0], [10, 0, 12, 0], [0, 6, 12, 6]] }"#;
    let d = err(load(doc));
    let x = find(&d, "W_PART_SHORTED");
    assert_eq!(x.parts, vec!["R2"]);
    assert!(x.message.contains("R2 has both pins on net"), "{}", x.message);
    // the same circuit without the wire across R2 is clean of it
    let ok = doc.replace("[6, 0, 10, 0], ", "");
    assert!(!err(load(&ok)).iter().any(|x| x.code == "W_PART_SHORTED"));
}

#[test]
fn a_part_across_a_short_to_ground_is_not_reported() {
    // the transmission-line example shorts the far end on purpose: its last capacitor sits across that short
    let text = std::fs::read_to_string(format!("{}/../../examples/transmission-lines/tline-shorted-end.bsc", env!("CARGO_MANIFEST_DIR"))).unwrap();
    assert!(!err(load(&text)).iter().any(|x| x.code == "W_PART_SHORTED"));
}
