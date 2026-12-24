//! What an output sources comes out of the supply pin, all of it: every regulator, amplifier, comparator and 555 took 0.5 uA too
//! little. The live engine, its currents at the part's own pins and the exported netlist in ngspice.
use bs_engine::{analysis, export, Circuit};

const LOADS: [f64; 7] = [0.0, 1e-7, 1e-6, 1e-3, -1e-7, -1e-6, -1e-3];

struct Block {
    name: &'static str,
    ty: &'static str,
    p: &'static str,
    /// the nets of its pins: SUP behind 1 Ohm from VIN, OUT with the load, 0, and A at 2 V, B at 1 V
    nets: &'static [&'static str],
    /// (supply pin, output pin)
    pins: (usize, usize),
    /// a switcher takes its output power from the input: the efficiency
    eff: Option<f64>,
}

const BLOCKS: [Block; 10] = [
    Block { name: "ldo", ty: "reg", p: r#"{"kind":"ldo","vset":3,"iq":4e-7}"#, nets: &["SUP", "OUT", "0"], pins: (0, 1), eff: None },
    Block { name: "ref", ty: "reg", p: r#"{"kind":"ref","vset":2.5,"iq":1e-6}"#, nets: &["SUP", "OUT", "0"], pins: (0, 1), eff: None },
    Block { name: "buck", ty: "reg", p: r#"{"kind":"buck","vset":3,"iq":1e-6,"eff":0.8,"ripple":0}"#, nets: &["SUP", "OUT", "0"], pins: (0, 1), eff: Some(0.8) },
    Block { name: "boost", ty: "reg", p: r#"{"kind":"boost","vset":9,"iq":1e-6,"eff":0.8,"ripple":0}"#, nets: &["SUP", "OUT", "0"], pins: (0, 1), eff: Some(0.8) },
    Block { name: "buckboost", ty: "reg", p: r#"{"kind":"buckboost","vset":5,"iq":1e-6,"eff":0.8,"ripple":0}"#, nets: &["SUP", "OUT", "0"], pins: (0, 1), eff: Some(0.8) },
    Block { name: "iso", ty: "reg", p: r#"{"kind":"iso","vset":5,"iq":1e-6,"eff":0.8,"ripple":0}"#, nets: &["SUP", "OUT", "0"], pins: (0, 1), eff: Some(0.8) },
    Block { name: "chargepump", ty: "reg", p: r#"{"kind":"chargepump","mult":2,"iq":1e-6,"eff":0.8,"ripple":0}"#, nets: &["SUP", "OUT", "0"], pins: (0, 1), eff: Some(0.8) },
    Block { name: "opamp", ty: "opamp", p: r#"{"iq":1e-6}"#, nets: &["A", "OUT", "OUT", "SUP", "0"], pins: (3, 2), eff: None },
    Block { name: "comparator", ty: "comparator", p: r#"{"iq":1e-6}"#, nets: &["A", "B", "OUT", "SUP", "0"], pins: (3, 2), eff: None },
    Block { name: "timer555", ty: "timer555", p: r#"{"iq":1e-6}"#, nets: &["0", "0", "OUT", "SUP", "CTRL", "0", "DIS", "SUP"], pins: (7, 2), eff: None },
];

/// `held`: the load is 1 kOhm to a source at this voltage. ngspice finds no operating point of a regulator on a bare current source.
fn circuit(b: &Block, load: f64, held: Option<f64>) -> Circuit {
    let mut parts = vec![];
    let mut labels = vec![];
    let mut x = 0;
    let mut place = |id: &str, ty: &str, p: &str, nets: &[&str]| {
        let pins: Vec<String> = nets
            .iter()
            .map(|n| {
                x += 2;
                if *n == "0" {
                    parts.push(format!(r#"{{"id":"G{x}","type":"gnd","pins":[[{x},0]]}}"#));
                } else {
                    labels.push(format!(r#"{{"name":"{n}","at":[{x},0]}}"#));
                }
                format!("[{x},0]")
            })
            .collect();
        parts.push(format!(r#"{{"id":"{id}","type":"{ty}","pins":[{}],"p":{p}}}"#, pins.join(",")));
    };
    place("VIN", "vdc", r#"{"v":6}"#, &["VIN", "0"]);
    place("RS", "res", r#"{"r":1}"#, &["VIN", "SUP"]);
    place("VA", "vdc", r#"{"v":2}"#, &["A", "0"]);
    place("VB", "vdc", r#"{"v":1}"#, &["B", "0"]);
    // a current source (out of its first pin) that draws `load` from the output, or drives it into the output
    let (a, c) = if load < 0.0 { ("OUT", "0") } else { ("0", "OUT") };
    match held {
        None => place("IL", "idc", &format!(r#"{{"i":{:e}}}"#, load.abs()), &[a, c]),
        Some(v) => {
            place("VL", "vdc", &format!(r#"{{"v":{v}}}"#), &["LOAD", "0"]);
            place("RL", "res", r#"{"r":1000}"#, &["OUT", "LOAD"]);
        }
    }
    place("U1", b.ty, b.p, b.nets);
    let json = format!(r#"{{"bsc":1,"name":"{}","parts":[{}],"wires":[],"labels":[{}]}}"#, b.name, parts.join(","), labels.join(","));
    bs_engine::load(&json).unwrap_or_else(|d| panic!("{}: {d:#?}", b.name))
}

/// The currents into the pins of U1 and the voltages of the supply and the output.
fn live(b: &Block, load: f64) -> (Vec<f64>, f64, f64) {
    let c = circuit(b, load, None);
    let op = analysis::op(&c).unwrap_or_else(|d| panic!("{} at {load:e} A: {d:#?}", b.name));
    let k = op.part_ids.iter().position(|p| p == "U1").unwrap();
    let v = |n: &str| op.node_v[c.nets.iter().position(|x| x.name == n).unwrap()];
    (op.pin_i[k].clone(), v("SUP"), v("OUT"))
}

#[test]
fn the_currents_of_a_block_add_up_and_the_supply_has_the_whole_load() {
    for b in &BLOCKS {
        let (i0, _, _) = live(b, 0.0);
        for load in LOADS {
            let (i, sup, out) = live(b, load);
            let sum: f64 = i.iter().sum();
            assert!(sum.abs() < 1e-12 + 1e-9 * load.abs(), "{} at {load:e} A: the pin currents add up to {sum:e} A", b.name);
            assert!((i[b.pins.1] + load).abs() < 1e-9 + 1e-6 * load.abs(), "{} at {load:e} A: output {:e} A", b.name, i[b.pins.1]);
            let more = i[b.pins.0] - i0[b.pins.0];
            match b.eff {
                _ if load <= 0.0 => assert!(more.abs() < 3e-9 + 1e-4 * load.abs(), "{} sinks {load:e} A: {more:e} A more from the supply", b.name),
                None if load >= 1e-6 => assert!((more - load).abs() < 3e-9 + 1e-3 * load, "{} at {load:e} A: {more:e} A more from the supply", b.name),
                // from 1 uW on the whole output power over the efficiency
                Some(eff) if load >= 1e-6 => assert!((more * sup * eff / (out * load) - 1.0).abs() < 5e-3, "{} at {load:e} A: {more:e} A more from {sup} V", b.name),
                _ => assert!((0.0..=load * 5.0).contains(&more), "{} at {load:e} A: {more:e} A more from the supply", b.name),
            }
        }
    }
}

#[test]
fn the_exported_netlist_draws_the_same_supply_current_in_ngspice() {
    bs_ngspice::require_ngspice!();
    for b in &BLOCKS {
        for load in LOADS {
            let (i, _, out) = live(b, load);
            let deck = export::to_spice_deck(&circuit(b, load, Some(out - 1e3 * load)), &[".options reltol=1e-6 vntol=1e-9 abstol=1e-13", ".op"]);
            let ng = bs_ngspice::run_netlist(&deck, &["v(VIN)", "v(SUP)", "v(OUT)"]).unwrap_or_else(|e| panic!("{} at {load:e} A: {e:?}\n{deck}", b.name));
            let (supply, vo) = (ng[0].1[0] - ng[1].1[0], ng[2].1[0]);
            // (a 555 has its reset pin on the supply as well)
            let ours: f64 = i.iter().zip(b.nets).filter(|(_, n)| **n == "SUP").map(|(x, _)| x).sum();
            assert!((supply - ours).abs() < 2e-8 + 1e-4 * ours.abs(), "{} at {load:e} A: supply {ours:e} A, ngspice {supply:e} A", b.name);
            assert!((vo - out).abs() < 1e-3, "{} at {load:e} A: output {out} V, ngspice {vo} V", b.name);
        }
    }
}
