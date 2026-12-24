//! LTspice and KiCad projects with one user subcircuit, for the tests of the pin map (`bs-import/tests/subckt_pins.rs`, and
//! `bs-cli/tests/import_subckt_pins.rs` with Simulate as the judge).
//!
//! Node k (from 1) of the subcircuit has a load of k kOhm to ground, and every pin is fed from 10 V through 1 kOhm. So the pin on node k is
//! at 10 V * k / (k + 1), a voltage no other node has: a swapped pin shows, whatever the part.
#![allow(dead_code)]

/// A pin of the symbol: name, place in grid steps from the middle (x to the right, y down).
pub type Pin = (&'static str, i32, i32);
/// A transistor: drain, gate, source. The names say nothing, so the import cannot take one of its own parts for it.
pub const SWITCH: &[Pin] = &[("T1", 2, -4), ("T2", -4, 0), ("T3", 2, 4)];
/// An op-amp: in+, in-, out, v+, v-, with a free row between the two inputs.
pub const OPAMP: &[Pin] = &[("T1", -6, -2), ("T2", -6, 2), ("T3", 6, 0), ("T4", -2, -6), ("T5", -2, 6)];
/// Eight pins, with a free row on each side.
pub const EIGHT: &[Pin] = &[("A", -8, -6), ("B", -8, -4), ("C", -8, 0), ("D", -8, 2), ("E", 8, -6), ("F", 8, -2), ("G", 8, 0), ("H", 8, 2)];

/// The voltage of a pin on node `k`, from 1.
pub fn volts(k: usize) -> f64 {
    10.0 * k as f64 / (k as f64 + 1.0)
}

pub fn lib(name: &str, nodes: &[&str]) -> String {
    let loads: String = nodes.iter().enumerate().map(|(k, n)| format!("R{0} {n} 0 {0}k\n", k + 1)).collect();
    format!("* a user's own library\n.subckt {name} {}\n{loads}.ends {name}\n", nodes.join(" "))
}

/// `.asc` and `.asy`: `order[k]` is the SpiceOrder of pin k, `listed` the order in which the pins stand in the `.asy`.
pub fn ltspice(pins: &[Pin], order: &[usize], listed: &[usize]) -> (String, String) {
    let mut asy = String::from("Version 4\nSymbolType BLOCK\nRECTANGLE Normal -32 -32 32 32\nSYMATTR Prefix X\nSYMATTR Value MYPART\n");
    let mut asc = String::from("Version 4\nSHEET 1 2000 2000\nSYMBOL voltage 0 0 R0\nSYMATTR InstName V1\nSYMATTR Value 10\nFLAG 0 16 VS\nFLAG 0 96 0\nSYMBOL my 640 640 R0\nSYMATTR InstName X1\n");
    for &k in listed {
        let (n, x, y) = pins[k];
        asy += &format!("PIN {} {} NONE 0\nPINATTR PinName {n}\nPINATTR SpiceOrder {}\n", x * 16, y * 16, order[k]);
    }
    for (k, (_, x, y)) in pins.iter().enumerate() {
        // the symbol `res` has its ends 16 to the right of its origin, 16 and 96 below it
        let r = k * 160;
        asc += &format!("FLAG {} {} P{k}\n", 640 + x * 16, 640 + y * 16);
        asc += &format!("SYMBOL res {r} 1200 R0\nSYMATTR InstName R{k}\nSYMATTR Value 1k\nFLAG {0} 1216 VS\nFLAG {0} 1296 P{k}\n", r + 16);
    }
    asc += "TEXT 0 1500 Left 2 !.op\nTEXT 0 1600 Left 2 !.lib my.lib\n";
    (asc, asy)
}

/// A `.kicad_sch` whose symbol pins are numbered from 1 in the order of `pins`, with `Sim.Library` and `Sim.Pins` as given.
pub fn kicad(pins: &[Pin], library: &str, sim_pins: &str) -> String {
    const F: &str = "(effects (font (size 1.27 1.27)))";
    const U: &str = "00000000-0000-0000-0000-0000000000";
    let mm = |g: i32| g as f64 * 1.27;
    let pin = |x: f64, y: f64, n: usize, name: &str| {
        let a = if x < 0.0 && x.abs() >= y.abs() { 0 } else if x > 0.0 && x.abs() >= y.abs() { 180 } else if y > 0.0 { 270 } else { 90 };
        format!("(pin passive line (at {x} {y} {a}) (length 1.27) (name \"{name}\" {F}) (number \"{n}\" {F}))")
    };
    let sym = |lib: &str, r: &str, body: String| {
        format!("(symbol \"{lib}\" (pin_names (offset 0)) (in_bom yes) (on_board yes) (property \"Reference\" \"{r}\" (at 0 0 0) {F}) (property \"Value\" \"x\" (at 0 0 0) {F}) (symbol \"{}_1_1\" {body}))", lib.rsplit(':').next().unwrap())
    };
    let two = |a: &str, b: &str| format!("{} {}", pin(0.0, 3.81, 1, a), pin(0.0, -3.81, 2, b));
    let own: String = pins.iter().enumerate().map(|(k, (n, x, y))| pin(mm(*x), -mm(*y), k + 1, n)).collect();
    let libs = [sym("Device:R", "R", two("~", "~")), sym("Simulation_SPICE:VDC", "V", two("+", "-")), sym("own:MYPART", "U", own)].concat();
    let mut n = 0;
    let mut out = String::new();
    let mut place = |lib: &str, r: &str, val: &str, x: f64, y: f64, extra: &[(&str, &str)]| {
        n += 1;
        let props: String = extra.iter().map(|(k, v)| format!("(property \"{k}\" \"{v}\" (at {x} {y} 0) {F})")).collect();
        out += &format!("(symbol (lib_id \"{lib}\") (at {x} {y} 0) (unit 1) (in_bom yes) (on_board yes) (dnp no) (uuid \"{U}{n:02}\") (property \"Reference\" \"{r}\" (at {x} {y} 0) {F}) (property \"Value\" \"{val}\" (at {x} {y} 0) {F}) {props} (instances (project \"t\" (path \"/{U}99\" (reference \"{r}\") (unit 1)))))\n");
    };
    place("own:MYPART", "U1", "MYPART", 101.6, 50.8, &[("Sim.Library", library), ("Sim.Name", "MYPART"), ("Sim.Device", "SUBCKT"), ("Sim.Pins", sim_pins)]);
    place("Simulation_SPICE:VDC", "V1", "10", 25.4, 50.8, &[("Sim.Device", "V"), ("Sim.Type", "DC"), ("Sim.Params", "dc=10"), ("Sim.Pins", "1=+ 2=-")]);
    for k in 0..pins.len() {
        place("Device:R", &format!("R{}", k + 1), "1k", 25.4 + 12.7 * k as f64, 101.6, &[]);
    }
    let mut lab = |name: &str, x: f64, y: f64| out += &format!("(global_label \"{name}\" (shape input) (at {x} {y} 0) {F} (uuid \"{U}98\"))\n");
    lab("VS", 25.4, 46.99);
    lab("GND", 25.4, 54.61);
    for (k, (_, x, y)) in pins.iter().enumerate() {
        lab(&format!("P{k}"), 101.6 + mm(*x), 50.8 + mm(*y));
        lab("VS", 25.4 + 12.7 * k as f64, 97.79);
        lab(&format!("P{k}"), 25.4 + 12.7 * k as f64, 105.41);
    }
    format!("(kicad_sch (version 20231120) (generator \"eeschema\") (uuid \"{U}99\") (paper \"A4\") (lib_symbols {libs})\n{out} (sheet_instances (path \"/\" (page \"1\"))))")
}

/// `Sim.Pins` in the order `listed`: symbol pin k + 1 on the model pin `of[k]`.
pub fn sim_pins(of: &[&str], listed: &[usize]) -> String {
    listed.iter().map(|&k| format!("{}={}", k + 1, of[k])).collect::<Vec<_>>().join(" ")
}

/// Every order of 1, 2, 3.
pub const SIX: [[usize; 3]; 6] = [[1, 2, 3], [1, 3, 2], [2, 1, 3], [2, 3, 1], [3, 1, 2], [3, 2, 1]];
