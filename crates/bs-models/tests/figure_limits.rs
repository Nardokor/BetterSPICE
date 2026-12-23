//! A simple fit runs live only when every figure of it is right: a transistor whose gain the fit cannot follow, an IGBT
//! behind the bench of a MOSFET, an LED without its breakdown, and depletion MOSFETs, whose threshold keeps its sign.

use bs_models::generic::{GenericJob, GenericOut, GenericWorker};
use serde_json::{json, Value};

const LIB: &str = "* parts whose simple fit used to be wrong
.subckt QBR C B E
Q1 C B E QX
R1 B E 10k
.model QX NPN(IS=1e-14 BF=100 VAF=80)
.ends
.subckt PWR12 1 2 3
M1 b 2 3 3 MX
Q1 3 b 1 QP
.model MX NMOS(LEVEL=1 VTO=5 KP=2)
.model QP PNP(IS=1e-12 BF=1)
.ends
.subckt DEPN D G S
M1 D G S S MD
D1 S D DB
.model MD NMOS(LEVEL=1 VTO=-1.2 KP=0.4 LAMBDA=0.01)
.model DB D(IS=1e-12 BV=250)
.ends
.subckt DEPP D G S
M1 D G S S MP
D1 D S DP
.model MP PMOS(LEVEL=1 VTO=1.2 KP=0.4 LAMBDA=0.01)
.model DP D(IS=1e-12 BV=250)
.ends
.subckt LEDX A K
D1 A m DL
R1 m K 12
.model DL D(IS=1e-19 N=1.9 RS=0.5 BV=5 IBV=1m)
.ends
.subckt PAIR A K
D1 A K DP
D2 K A DP
.model DP D(IS=1e-12 N=1.5 RS=0.1)
.ends
.end
";

fn run(name: &str, kind: &str) -> GenericOut {
    let dir = std::env::temp_dir().join(format!("bs-figures-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("parts.lib");
    std::fs::write(&path, LIB).unwrap();
    let (line, head) = LIB.lines().enumerate().find(|(_, l)| l.starts_with(".subckt") && l.split_whitespace().nth(1) == Some(name)).unwrap();
    let pins = head.split_whitespace().skip(2).map(String::from).collect();
    let o = GenericWorker::new(vec![]).run(&GenericJob { id: name.into(), mpn: name.into(), kind: kind.into(), ty: "subckt".into(), path, line: line + 1, pins, timeout: 20, ..Default::default() });
    let _ = std::fs::remove_dir_all(&dir);
    o
}

/// The parameters of a live simple fit, none when the part runs on something else.
fn simple(o: &GenericOut) -> Option<&Value> {
    o.params.as_ref().filter(|_| o.family == "params" && !o.over_limit)
}

#[test]
fn a_fit_with_a_wrong_figure_does_not_run_live() {
    // the resistor takes most of 100 uA, so the gain at 1 mA says nothing about the current at 100 uA
    let o = run("QBR", "npn");
    assert!(simple(&o).is_none(), "{} {:?}", o.how, o.params);
    // the vendor's own network has the resistor
    assert_eq!((o.class.as_str(), o.family.as_str(), o.over_limit), ("equivalent", "network", false), "{} {} {:?}", o.how, o.reason, o.attempts);
    let first = o.attempts.iter().find(|a| a.family == "params").unwrap();
    assert!(first.over_limit && first.why.contains("collector current at 100 uA base current"), "{first:?}");
}

#[test]
fn an_led_keeps_its_breakdown() {
    let o = run("LEDX", "led");
    let p = simple(&o).unwrap_or_else(|| panic!("{} {} {:?}", o.family, o.how, o.attempts));
    assert_eq!(p["type"], "led");
    assert!((p["params"]["bv"].as_f64().unwrap_or(0.0) - 5.0).abs() < 0.2, "{p}");
    assert!(p["fit_err"]["vbr_1m"].as_f64().is_some_and(|e| e < 0.1), "{p}");
}

#[test]
fn two_diodes_back_to_back_do_not_run_as_one() {
    // forward the pair is one good diode, so only the reverse side tells
    let o = run("PAIR", "diode");
    assert!(simple(&o).is_none(), "{} {:?}", o.how, o.params);
    assert!(o.attempts.iter().any(|a| a.why.contains("reverse voltage at 1 mA")), "{:?}", o.attempts);
}

#[test]
fn an_igbt_behind_the_bench_of_a_mosfet_is_no_mosfet() {
    let o = run("PWR12", "nmos");
    assert!(simple(&o).is_none(), "{} {:?}", o.how, o.params);
    assert!(o.attempts.iter().any(|a| a.why.contains("Conducts like an IGBT")), "{:?}", o.attempts);
    assert!(matches!(o.family.as_str(), "igbt" | "network") && !o.over_limit, "{} {} {}", o.family, o.how, o.reason);
}

#[test]
fn a_depletion_mosfet_keeps_the_sign_of_its_threshold() {
    for (name, kind, s) in [("DEPN", "nmos", 1.0), ("DEPP", "pmos", -1.0)] {
        let o = run(name, kind);
        let rec = simple(&o).unwrap_or_else(|| panic!("{name}: {} {}", o.how, o.reason));
        let vto = rec["params"]["vto"].as_f64().unwrap() * s;
        assert!((vto + 1.2).abs() < 0.03, "{name}: VTO {vto}");
        assert!(rec["fit_err"]["id_0"].as_f64().unwrap() < 0.05, "{name}: {}", rec["fit_err"]);
        // on at 0 V gate, off at -2 V: 5 V through 100 ohm
        let drain = |vg: f64| {
            let doc = json!({ "bsc": 1, "name": "t", "parts": [
                { "id": "V1", "type": "vdc", "pins": [[0, 0], [0, 4]], "p": { "v": 5.0 * s } },
                { "id": "R1", "type": "res", "pins": [[0, 0], [8, 0]], "p": { "r": 100 } },
                { "id": "V2", "type": "vdc", "pins": [[4, 2], [4, 4]], "p": { "v": vg * s } },
                { "id": "M1", "type": rec["type"], "variant": rec["variant"], "pins": [[8, 0], [4, 2], [8, 4]], "p": rec["params"] },
                { "id": "G1", "type": "gnd", "pins": [[0, 4]] }, { "id": "G2", "type": "gnd", "pins": [[4, 4]] }, { "id": "G3", "type": "gnd", "pins": [[8, 4]] }],
                "wires": [], "labels": [] });
            let op = bs_engine::analysis::op(&bs_engine::load(&doc.to_string()).unwrap()).unwrap();
            let k = op.part_ids.iter().position(|i| i == "R1").unwrap();
            op.pin_i[k][0].abs()
        };
        assert!(drain(0.0) > 0.045, "{name}: {} A at 0 V", drain(0.0));
        assert!(drain(-2.0) < 1e-6, "{name}: {} A at -2 V", drain(-2.0));
    }
}
