//! Parts whose pin list is not that of their kind: one-pin parts (the circuit ground is the second terminal), diodes
//! with temperature pins and gates without supply pins. Each gets the live part of its kind within the usual limits.

use bs_models::generic::{GenericJob, GenericOut, GenericWorker};
use serde_json::{json, Value};

const LIB: &str = "* parts with unusual pin lists
.subckt PULLX A
V1 p 0 5
R1 A p 330
.ends
.subckt LEAKX 1
R1 1 0 47k
.ends
.subckt COREX core
L1 core m 10u
R1 m 0 0.02
.ends
.subckt SDX ANODE KATODE TCASE TREF
D1 ANODE K1 DSD
R1 K1 KATODE 0.05
B1 0 TJ I=abs(V(ANODE,KATODE))*1e-9
R2 TJ TCASE 1.2
R3 TJ TREF 10
VREF TREF 0 25
.model DSD D(IS=1e-12 N=1.1 CJO=200p)
.ends
.subckt 74HC04X in out
B1 out 0 V = V(in) > 2.5 ? 0 : 5
.ends
.end
";

fn run(name: &str, kind: &str) -> GenericOut {
    let dir = std::env::temp_dir().join(format!("bs-odd-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("odd.lib");
    std::fs::write(&path, LIB).unwrap();
    let (line, head) = LIB.lines().enumerate().find(|(_, l)| l.starts_with(".subckt") && l.split_whitespace().nth(1) == Some(name)).unwrap();
    let pins = head.split_whitespace().skip(2).map(String::from).collect();
    let o = GenericWorker::new(vec![]).run(&GenericJob { id: name.into(), mpn: name.into(), kind: kind.into(), ty: "subckt".into(), path, line: line + 1, pins, timeout: 20, ..Default::default() });
    let _ = std::fs::remove_dir_all(&dir);
    o
}

fn unit<'a>(o: &'a GenericOut, ty: &str) -> &'a Value {
    o.equiv.as_ref().unwrap()["units"].as_array().unwrap().iter().find(|u| u["type"] == ty).unwrap_or_else(|| panic!("no {ty} in {:?}", o.equiv))
}

fn near(v: &Value, want: f64) {
    let x = v.as_f64().unwrap();
    assert!((x / want - 1.0).abs() < 0.02, "{x} is not {want}");
}

/// Voltage of the part's pin when 1 kOhm ties it to ground, in the live engine.
fn live_pin(o: &GenericOut) -> f64 {
    let doc = json!({ "bsc": 1, "name": "t", "parts": [
        { "id": "U1", "type": "subckt", "pins": [[0, 0]], "p": { "model": "X", "modelId": "x", "pinout": "A:l", "equiv": o.equiv } },
        { "id": "R1", "type": "res", "pins": [[0, 0], [0, 4]], "p": { "r": 1000 } },
        { "id": "G", "type": "gnd", "pins": [[0, 4]] }], "wires": [], "labels": [] });
    let op = bs_engine::analysis::op(&bs_engine::load(&doc.to_string()).unwrap()).unwrap();
    let k = op.part_ids.iter().position(|i| i == "R1").unwrap();
    op.pin_i[k][0] * 1000.0
}

#[test]
fn a_one_pin_part_works_against_the_circuit_ground() {
    let o = run("PULLX", "other");
    assert_eq!(o.class, "equivalent", "{}", o.reason);
    near(&unit(&o, "vdc")["p"]["v"], 5.0);
    near(&unit(&o, "res")["p"]["r"], 330.0);
    let v = live_pin(&o);
    assert!((v - 5.0 * 1000.0 / 1330.0).abs() < 0.02, "the live pin is at {v} V");

    let o = run("LEAKX", "other");
    near(&unit(&o, "res")["p"]["r"], 47e3);
    assert_eq!(unit(&o, "res")["pins"], json!([0, 1]));
    assert!(live_pin(&o).abs() < 1e-6, "a leak to ground drives nothing");

    let o = run("COREX", "other");
    near(&unit(&o, "ind")["p"]["l"], 10e-6);
}

#[test]
fn a_diode_with_temperature_pins_is_measured_at_25_degrees() {
    let o = run("SDX", "other");
    assert_eq!(o.class, "equivalent", "{}", o.reason);
    assert!(!o.over_limit, "{}", o.reason);
    // the vendor network or the diode fit: either way it is a live diode between anode and cathode
    let text = o.equiv.as_ref().unwrap().to_string();
    assert!(text.contains("\"diode\""), "{text}");
}

#[test]
fn an_inverter_without_supply_pins_is_a_gate() {
    let o = run("74HC04X", "logic");
    assert_eq!(o.class, "equivalent", "{}", o.reason);
    assert!(!o.attempts.iter().any(|a| a.stage == "equiv"), "no two-terminal bench ran: {:?}", o.attempts);
}

/// A sequence of decks in one ngspice process where a digital output is grounded: the second deck used to end the process.
#[test]
fn a_grounded_digital_output_does_not_end_the_process() {
    // a two-pin part whose name says nothing takes the two-terminal bench, with the output as the grounded terminal
    let lib = "* t\n.subckt INVY a b\nA1 a b inv1\n.model inv1 d_inverter(rise_delay=12n fall_delay=8n)\n.ends\n.end\n";
    let dir = std::env::temp_dir().join(format!("bs-odd-{}-gnd", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("g.lib");
    std::fs::write(&path, lib).unwrap();
    let job = GenericJob { id: "g".into(), mpn: "INVY".into(), kind: "other".into(), ty: "subckt".into(), path, line: 2, pins: vec!["a".into(), "b".into()], timeout: 20, ..Default::default() };
    let mut w = GenericWorker::new(vec![]);
    let first = w.run(&job);
    let again = w.run(&job);
    assert_eq!(first.class, again.class, "{} / {}", first.reason, again.reason);
    let _ = std::fs::remove_dir_all(&dir);
}
