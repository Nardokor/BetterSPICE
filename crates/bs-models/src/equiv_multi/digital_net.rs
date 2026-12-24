//! The digital cells of a vendor model (XSPICE `A` cards) as one engine part `dnet` (bs-engine `devices/dnet.rs`).
//!
//! [`Card::read`] reads a card, [`build`] joins the cards of a model into the `net` text, [`to_spice`] writes that text
//! back as cards for the ngspice comparison, and [`drive_check`] runs the vendor model in ngspice and the record in the live
//! engine side by side on the same input pulses.
//!
//! A node that a digital port shares with an analog element or a box pin gets the bridge ngspice puts there by itself
//! (measured on ngspice 47 without a `vcc` parameter): an input reads 1 above 1.65 V, an output drives 0 V or 3.3 V, 1.65 V
//! when unknown. A node that is both driven and read that way gets ngspice's bidirectional bridge: the same levels behind
//! 20 Ohm, at most 20 mA, and the reading cell sees the driver's own state. A tri-state one is refused by name.

use crate::fit_error::FitError;
use std::collections::{HashMap, HashSet};

use bs_engine::devices::dnet::{Cell, In, Net};
use serde_json::{json, Value};

use super::network::{equiv_value, Network, GND_NODE};
use super::PinRig;
use crate::ng::NgFail;

/// One port of a card: its node (None = `null`) and whether it reads inverted.
pub type Port = (Option<String>, bool);

/// A digital card with its nodes resolved and its model's numbers.
#[derive(Clone, Debug)]
pub struct Card {
    /// the XSPICE model type, lower case
    pub ty: String,
    /// the ports in card order; a vector `[a b]` is one entry
    pub ports: Vec<Vec<Port>>,
    pub nums: HashMap<String, f64>,
}

/// The model types this module translates.
pub fn known(ty: &str) -> bool {
    matches!(ty, "adc_bridge" | "dac_bridge" | "d_pullup" | "d_pulldown") || gate(ty).is_some()
}

/// (element of `net`, the parameters after its outputs in order, number of input ports, number of outputs)
fn gate(ty: &str) -> Option<(&'static str, &'static [&'static str], usize, usize)> {
    const RF: &[&str] = &["rise_delay", "fall_delay"];
    const FF: &[&str] = &["clk_delay", "set_delay", "reset_delay", "ic", "rise_delay", "fall_delay"];
    Some(match ty {
        "d_and" => ("and", RF, 1, 1),
        "d_nand" => ("nand", RF, 1, 1),
        "d_or" => ("or", RF, 1, 1),
        "d_nor" => ("nor", RF, 1, 1),
        "d_xor" => ("xor", RF, 1, 1),
        "d_xnor" => ("xnor", RF, 1, 1),
        "d_buffer" => ("buf", RF, 1, 1),
        "d_inverter" => ("inv", RF, 1, 1),
        "d_tristate" => ("tri", &["delay"], 2, 1),
        "d_open_c" => ("oc", &["open_delay", "fall_delay"], 1, 1),
        "d_open_e" => ("oe", &["rise_delay", "open_delay"], 1, 1),
        "d_dff" => ("dff", FF, 4, 2),
        "d_tff" => ("tff", FF, 4, 2),
        "d_jkff" => ("jkff", FF, 5, 2),
        "d_srff" => ("srff", FF, 5, 2),
        "d_dlatch" => ("dlat", &["data_delay", "enable_delay", "set_delay", "reset_delay", "ic", "rise_delay", "fall_delay"], 4, 2),
        "d_srlatch" => ("srlat", &["sr_delay", "enable_delay", "set_delay", "reset_delay", "ic", "rise_delay", "fall_delay"], 5, 2),
        _ => return None,
    })
}

/// The model name of an `A` card (its last token).
pub fn model_of(card: &str) -> Option<String> {
    card.split_whitespace().last().map(|s| s.to_ascii_lowercase())
}

impl Card {
    /// Read the card's ports; `node` resolves a name. Err when a port has a form without a digital meaning.
    pub fn read(card: &str, ty: &str, nums: HashMap<String, f64>, mut node: impl FnMut(&str) -> Result<String, String>) -> Result<Card, FitError> {
        let spaced = card.replace('[', " [ ").replace(']', " ] ").replace('~', " ~ ").replace(',', " ").replace('(', " ").replace(')', " ");
        let tok: Vec<&str> = spaced.split_whitespace().collect();
        let body = tok.get(1..tok.len().saturating_sub(1)).unwrap_or(&[]);
        let mut ports: Vec<Vec<Port>> = vec![];
        let mut open: Option<Vec<Port>> = None;
        let mut inv = false;
        for t in body {
            match *t {
                "[" => open = Some(vec![]),
                "]" => ports.push(open.take().ok_or("a ] without its [")?),
                "~" => inv = true,
                "%d" | "%v" => {}
                p if p.starts_with('%') => return Err(format!("a port of type {p}").into()),
                n => {
                    let port = (if n.eq_ignore_ascii_case("null") { None } else { Some(node(n)?) }, std::mem::take(&mut inv));
                    match &mut open {
                        Some(v) => v.push(port),
                        None => ports.push(vec![port]),
                    }
                }
            }
        }
        if open.is_some() {
            return Err("a [ without its ]".into());
        }
        Ok(Card { ty: ty.to_string(), ports, nums })
    }
}

fn num(x: f64) -> String {
    format!("{x:e}")
}

/// Digital nodes by name, and who drives and reads each.
#[derive(Default)]
struct Nodes {
    ids: HashMap<String, usize>,
    names: Vec<String>,
    driven: Vec<bool>,
    read: Vec<bool>,
    /// a driver that can let go of the node: a tri-state or open output, a pull-up
    weak: Vec<bool>,
}

impl Nodes {
    fn id(&mut self, n: &str) -> usize {
        if let Some(&k) = self.ids.get(n) {
            return k;
        }
        let k = self.names.len();
        self.ids.insert(n.to_string(), k);
        self.names.push(n.to_string());
        self.driven.push(false);
        self.read.push(false);
        self.weak.push(false);
        k
    }
}

/// The digital part of a model: its `net` text, the analog nodes on its pins, and the pins that are driven and read
/// ((pin, node of its level) each, for [`BIDI_I`]).
pub struct Built {
    pub net: String,
    pub pins: Vec<String>,
    pub both: Vec<(String, String)>,
}

/// The current from a driven and read pin (v(2)) to its level (v(3)): ngspice's `bidi_bridge` defaults, measured from -4 to 8 V. A high
/// level only gives current and a low one only takes it: a pin above 3.3 V at a high level carries none. The limits move with the level:
/// a jump at 1.65 V stopped the live engine at an edge (7448).
pub const BIDI_I: &str = "min(max((v(2)-v(3))/20,-0.02*min(max(v(3)/1.65,0),1)),0.02*min(max(2-v(3)/1.65,0),1))";

/// Join the cards. `analog`: every node an analog element or a box pin uses.
pub fn build(cards: &[Card], analog: &HashSet<String>) -> Result<Built, FitError> {
    let mut nd = Nodes::default();
    let mut lines: Vec<String> = vec![];
    let mut pins: Vec<String> = vec![];
    let mut pin = |n: &str| match pins.iter().position(|p| p == n) {
        Some(k) => k,
        None => {
            pins.push(n.to_string());
            pins.len() - 1
        }
    };
    // the analog side of every bridge is analog too
    let mut analog = analog.clone();
    analog.insert(GND_NODE.to_string());
    for c in cards {
        let side = match c.ty.as_str() {
            "adc_bridge" => 0,
            "dac_bridge" => 1,
            _ => continue,
        };
        analog.extend(c.ports.get(side).into_iter().flatten().filter_map(|p| p.0.clone()));
    }
    for c in cards {
        let g = |k: &str, d: f64| c.nums.get(k).copied().unwrap_or(d);
        let short = |s: &str| format!("a {} card with {s}", c.ty);
        if matches!(c.ty.as_str(), "adc_bridge" | "dac_bridge") {
            let [a, b] = &c.ports[..] else { return Err(short("the wrong number of ports").into()) };
            if a.len() != b.len() {
                return Err(short("vectors of different length").into());
            }
            for (i, o) in a.iter().zip(b) {
                let (Some(i), Some(o)) = (&i.0, &o.0) else { return Err(short("an open port").into()) };
                if c.ty == "adc_bridge" {
                    let k = nd.id(o);
                    nd.driven[k] = true;
                    lines.push(format!("adc {} {k} {} {} {} {}", pin(i), num(g("in_low", 0.1)), num(g("in_high", 0.9)), num(g("rise_delay", 1e-9)), num(g("fall_delay", 1e-9))));
                } else {
                    let k = nd.id(i);
                    nd.read[k] = true;
                    lines.push(format!("dac {k} {} {} {} {} {} {}", pin(o), num(g("out_low", 0.0)), num(g("out_high", 1.0)), num(g("out_undef", 0.5)), num(g("t_rise", 1e-9)), num(g("t_fall", 1e-9))));
                }
            }
            continue;
        }
        if matches!(c.ty.as_str(), "d_pullup" | "d_pulldown") {
            for p in c.ports.iter().flatten() {
                let Some(n) = &p.0 else { continue };
                let k = nd.id(n);
                nd.driven[k] = true;
                nd.weak[k] = true;
                lines.push(format!("{} > {k}", if c.ty == "d_pullup" { "pu" } else { "pd" }));
            }
            continue;
        }
        let (el, keys, ni, no) = gate(&c.ty).ok_or_else(|| short("no live part"))?;
        if c.ports.len() != ni + no {
            return Err(short("the wrong number of ports").into());
        }
        let mut t = vec![el.to_string()];
        for p in c.ports[..ni].iter().flatten() {
            t.push(match &p.0 {
                None => "-".into(),
                Some(n) => {
                    let k = nd.id(n);
                    nd.read[k] = true;
                    format!("{}{k}", if p.1 { "~" } else { "" })
                }
            });
        }
        t.push(">".into());
        for p in &c.ports[ni..] {
            let [(n, inv)] = &p[..] else { return Err(short("a vector output").into()) };
            if *inv {
                return Err(short("an inverted output").into());
            }
            t.push(match n {
                None => "-".into(),
                Some(n) => {
                    let k = nd.id(n);
                    nd.driven[k] = true;
                    nd.weak[k] |= matches!(c.ty.as_str(), "d_tristate" | "d_open_c" | "d_open_e");
                    k.to_string()
                }
            });
        }
        t.extend(keys.iter().map(|k| num(g(k, if *k == "ic" { 0.0 } else { 1e-9 }))));
        lines.push(t.join(" "));
    }
    let mut both = vec![];
    for k in 0..nd.names.len() {
        if !analog.contains(&nd.names[k]) {
            continue;
        }
        match (nd.driven[k], nd.read[k]) {
            (true, true) if nd.weak[k] => return Err("a pin that is a tri-state digital output and a digital input (a bidirectional bridge has no live part)".into()),
            (true, true) => {
                let level = format!("level of {}", nd.names[k]);
                lines.push(format!("dac {k} {} 0 3.3 1.65 1e-9 1e-9", pin(&level)));
                both.push((nd.names[k].clone(), level));
            }
            (true, false) => lines.push(format!("dac {k} {} 0 3.3 1.65 1e-9 1e-9", pin(&nd.names[k]))),
            _ => lines.push(format!("adc {} {k} 1.65 1.65 1e-9 1e-9", pin(&nd.names[k]))),
        }
    }
    let net = lines.join(";");
    // the engine must read what was written
    Net::parse(&net, pins.len())?;
    Ok(Built { net, pins, both })
}

/// The `net` text of unit `j` as XSPICE cards on the ngspice nodes `n` of its pins.
pub fn to_spice(net: &str, n: &[String], j: usize) -> Vec<String> {
    let Ok(net) = Net::parse(net, n.len()) else { return vec![] };
    let mut out = vec![];
    let node = |k: usize| format!("dn{j}_{k}");
    let input = |i: &In| i.node.map_or("null".to_string(), |k| format!("{}{}", if i.inv { "~" } else { "" }, node(k)));
    let mut card = |ports: String, model: String| {
        let k = out.len();
        out.push(format!("adn{j}_{k} {ports} mdn{j}_{k}"));
        out.push(format!(".model mdn{j}_{k} {model}"));
    };
    for a in &net.adc {
        card(format!("[{}] [{}]", n[a.pin], node(a.node)), format!("adc_bridge(in_low={:e} in_high={:e} rise_delay={:e} fall_delay={:e})", a.lo, a.hi, a.rise, a.fall));
    }
    for d in &net.dac {
        card(format!("[{}] [{}]", node(d.node), n[d.pin]), format!("dac_bridge(out_low={:e} out_high={:e} out_undef={:e} t_rise={:e} t_fall={:e})", d.lo, d.hi, d.un, d.rise, d.fall));
    }
    for g in &net.gates {
        let ty = match g.cell {
            Cell::And => "d_and",
            Cell::Nand => "d_nand",
            Cell::Or => "d_or",
            Cell::Nor => "d_nor",
            Cell::Xor => "d_xor",
            Cell::Xnor => "d_xnor",
            Cell::Buf => "d_buffer",
            Cell::Inv => "d_inverter",
            Cell::Tri => "d_tristate",
            Cell::Oc => "d_open_c",
            Cell::Oe => "d_open_e",
            Cell::Pu => "d_pullup",
            Cell::Pd => "d_pulldown",
            Cell::Dff => "d_dff",
            Cell::Jkff => "d_jkff",
            Cell::Tff => "d_tff",
            Cell::Srff => "d_srff",
            Cell::Dlat => "d_dlatch",
            Cell::Srlat => "d_srlatch",
        };
        let ins: Vec<String> = g.ins.iter().map(input).collect();
        let vector = matches!(g.cell, Cell::And | Cell::Nand | Cell::Or | Cell::Nor | Cell::Xor | Cell::Xnor);
        let ins = if vector { format!("[{}]", ins.join(" ")) } else { ins.join(" ") };
        let outs: Vec<String> = g.outs.iter().map(|o| o.map_or("null".into(), node)).collect();
        let keys = gate(ty).map_or(&[][..], |x| x.1);
        // ngspice takes `ic` as an integer
        let ps: Vec<String> = keys.iter().zip(&g.t).map(|(k, v)| if *k == "ic" { format!("ic={}", *v as i64) } else { format!("{k}={v:e}") }).collect();
        card(format!("{ins} {}", outs.join(" ")), if ps.is_empty() { ty.to_string() } else { format!("{ty}({})", ps.join(" ")) });
    }
    out
}

/// Box pins the digital network reads and drives, through the analog elements around it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sides {
    pub reads: Vec<usize>,
    pub drives: Vec<usize>,
}

/// Follow the units from the network's input bridges back to the box pins, and from its output bridges on to them.
pub fn sides(net: &Network) -> Sides {
    let gnd = net.npins + net.nodes;
    let (mut from, mut to): (Vec<usize>, Vec<usize>) = (vec![], vec![]);
    for u in net.units.iter().filter(|u| u.ty == "dnet") {
        let Some(n) = u.p.get("net").and_then(|v| v.as_str()).and_then(|s| Net::parse(s, u.pins.len()).ok()) else { continue };
        from.extend(n.adc.iter().map(|a| u.pins[a.pin]));
        to.extend(n.dac.iter().map(|d| u.pins[d.pin]));
    }
    // (nodes a unit's terminals sit on, nodes it only senses)
    let split = |u: &super::network::NetUnit| -> (Vec<usize>, Vec<usize>) {
        let t = if matches!(u.ty, "bsrc" | "vcvs" | "vccs" | "cccs" | "ccvs" | "vswitch") { 2 } else { u.pins.len() };
        (u.pins[..t].to_vec(), u.pins[t..].to_vec())
    };
    let walk = |start: &[usize], back: bool| -> Vec<usize> {
        let mut seen: HashSet<usize> = start.iter().copied().filter(|&n| n != gnd).collect();
        let mut todo: Vec<usize> = seen.iter().copied().collect();
        let mut hit = vec![];
        while let Some(n) = todo.pop() {
            if n < net.npins {
                hit.push(n);
                continue;
            }
            for u in net.units.iter().filter(|u| u.ty != "dnet") {
                let (t, s) = split(u);
                // back: what sets this node (the other terminals and what the unit senses); on: what this node sets
                let next: Vec<usize> = if t.contains(&n) {
                    if back { t.into_iter().chain(s).collect() } else { t }
                } else if !back && s.contains(&n) {
                    t
                } else {
                    vec![]
                };
                for m in next {
                    if m != gnd && seen.insert(m) {
                        todo.push(m);
                    }
                }
            }
        }
        hit.sort_unstable();
        hit
    };
    Sides { reads: walk(&from, true), drives: walk(&to, false) }
}

/// What [`drive_check`] measured.
#[derive(Clone, Debug, Default)]
pub struct Driven {
    /// worst difference of a pin voltage, as a part of the 5 V swing
    pub err: f64,
    pub worst: String,
    pub samples: usize,
    pub inputs: usize,
    pub outputs: usize,
    /// outputs that changed in the vendor model
    pub moved: usize,
    /// the low and high level of the inputs
    pub levels: (f64, f64),
}

/// A supply or ground pin by its name: the voltage it holds on the bench. `ecl`: VCC at 0 V and VEE at -5.2 V.
fn rail(name: &str, ecl: bool) -> Option<f64> {
    let u = name.trim().to_ascii_uppercase();
    match u.as_str() {
        "VCC" | "VDD" | "V+" | "VCCA" | "VCCB" | "VCC1" | "VCC2" | "DPWR" => Some(if ecl { 0.0 } else { 5.0 }),
        "VSS" | "VEE" | "V-" => Some(if ecl { -5.2 } else { 0.0 }),
        "GND" | "DGND" | "AGND" | "GND1" | "GND2" => Some(0.0),
        _ => None,
    }
}

/// The input levels of the bench in turn, the next when no output moved: 5 V logic, then ECL on its supplies of 0 and -5.2 V, whose
/// inputs switch at -1.3 V and are high at 0 V as at 5 V (10116, 100107).
const LEVELS: [(f64, f64); 2] = [(0.0, 5.0), (-1.75, -0.9)];

/// The input that changes in each slot, from all inputs low: a fixed pseudo-random order, then every input high with each
/// one dipped, and every input low with each one raised. Random pulses alone almost never bring the 11 inputs of an AND gate
/// or the 18 of a comparator to the state its output moves in (AND11, 100166).
fn pulse_order(n: usize) -> Vec<usize> {
    let mut order = vec![];
    let mut level = vec![false; n];
    let mut r: u32 = 0x2545_f491;
    for _ in 1..(24 * n).clamp(96, 480) {
        r ^= r << 13;
        r ^= r >> 17;
        r ^= r << 5;
        let i = (r >> 8) as usize % n;
        level[i] = !level[i];
        order.push(i);
    }
    for want in [true, false] {
        for i in 0..n {
            if level[i] != want {
                level[i] = want;
                order.push(i);
            }
        }
        for i in 0..n {
            order.extend([i, i]);
        }
    }
    order
}

/// The vendor model in ngspice and the record in the live engine on the same input pulses: one input changes at a time in
/// [`pulse_order`], and every driven pin is compared just before the next change. Inputs come through 100 Ohm,
/// a pin that is also an output through 1 kOhm, and an output sits on 10 kOhm to the middle of the levels, which shows a released
/// output. The levels are the first of [`LEVELS`] an output of the vendor model answers.
pub fn drive_check(rig: &mut PinRig, net: &Network, names: &[String]) -> Result<Result<Driven, FitError>, NgFail> {
    let first = pulse_check(rig, net, names, LEVELS[0])?;
    if matches!(&first, Ok(d) if d.moved == 0) {
        match pulse_check(rig, net, names, LEVELS[1]) {
            Ok(Ok(d)) if d.moved > 0 => return Ok(Ok(d)),
            Err(e) if e.fatal || rig.dead => return Err(e),
            _ => {}
        }
    }
    Ok(first)
}

/// [`drive_check`] at one pair of levels.
fn pulse_check(rig: &mut PinRig, net: &Network, names: &[String], (low, high): (f64, f64)) -> Result<Result<Driven, FitError>, NgFail> {
    let s = sides(net);
    let name = |k: usize| names.get(k).cloned().unwrap_or_else(|| (k + 1).to_string());
    let held: Vec<Option<f64>> = (0..net.npins).map(|k| rail(&name(k), low < 0.0)).collect();
    let ins: Vec<usize> = s.reads.iter().copied().filter(|&k| held[k].is_none()).collect();
    let outs: Vec<usize> = s.drives.iter().copied().filter(|&k| held[k].is_none()).collect();
    if outs.is_empty() || ins.is_empty() {
        return Ok(Err("no pin pair of a digital input and output to check".into()));
    }
    // a slot is long against the slowest path: 20 of the longest delays
    let longest = net
        .units
        .iter()
        .filter(|u| u.ty == "dnet")
        .filter_map(|u| u.p.get("net").and_then(|v| v.as_str()).and_then(|s| Net::parse(s, u.pins.len()).ok()))
        .flat_map(|n| n.gates.into_iter().flat_map(|g| g.t).chain(n.adc.into_iter().flat_map(|a| [a.rise, a.fall])).chain(n.dac.into_iter().flat_map(|d| [d.rise, d.fall])))
        .filter(|t| *t < 1.0)
        .fold(0.0_f64, f64::max);
    let slot = (20.0 * longest).clamp(2e-7, 2e-2);
    let order = pulse_order(ins.len());
    let slots = order.len() + 1;
    let edge = 0.01 * slot;
    let mut pts: Vec<Vec<(f64, f64)>> = vec![vec![(0.0, low)]; ins.len()];
    let mut level = vec![false; ins.len()];
    for (k, &i) in order.iter().enumerate() {
        let t = (k + 1) as f64 * slot;
        pts[i].push((t, if level[i] { high } else { low }));
        level[i] = !level[i];
        pts[i].push((t + edge, if level[i] { high } else { low }));
    }
    let stop = slots as f64 * slot;
    // the bench, once for each engine: (source volts or points, resistance) of every pin
    let load = |k: usize| -> (Option<usize>, f64, f64) {
        if let Some(v) = held[k] {
            return (None, v, 1.0);
        }
        match (ins.iter().position(|&i| i == k), outs.contains(&k)) {
            (Some(i), both) => (Some(i), low, if both { 1e3 } else { 100.0 }),
            (None, true) => (None, 0.5 * (low + high), 1e4),
            _ => (None, 0.0, 1e6),
        }
    };
    let mut src = vec![];
    for k in 0..net.npins {
        let (i, v, r) = load(k);
        match i {
            Some(i) => src.push(format!("vdk{k} sdk{k} 0 pwl({})", pts[i].iter().map(|p| format!("{:e} {:e}", p.0, p.1)).collect::<Vec<_>>().join(" "))),
            None => src.push(format!("vdk{k} sdk{k} 0 dc {v:e}")),
        }
        src.push(format!("rdk{k} sdk{k} p{k} {r:e}"));
    }
    rig.nodes = (0..net.npins).map(|k| format!("p{k}")).collect();
    let run = rig.run("digital network", &src, &format!(".tran {:e} {stop:e}", slot / 10.0));
    rig.nodes = vec!["0".into(); net.npins];
    let p = run?;

    let live = match live_run(net, &load, &pts, stop, slot / 4.0) {
        Ok(w) => w,
        Err(m) => return Ok(Err(m)),
    };
    let at = |t: &[f64], y: &[f64], x: f64| -> f64 {
        let k = t.partition_point(|&a| a < x);
        if k == 0 || k >= t.len() {
            return y.get(k.min(y.len().saturating_sub(1))).copied().unwrap_or(f64::NAN);
        }
        let (a, b) = (t[k - 1], t[k]);
        if b > a { y[k - 1] + (y[k] - y[k - 1]) * (x - a) / (b - a) } else { y[k] }
    };
    let mut d = Driven { inputs: ins.len(), outputs: outs.len(), levels: (low, high), ..Default::default() };
    for &k in &outs {
        let Some(yv) = p.get(&format!("v(p{k})")) else { return Ok(Err(format!("ngspice gave no voltage for pin {}", name(k)).into())) };
        let Some(yl) = live.get(&format!("V(Q{k})")) else { return Ok(Err(format!("the live engine gave no voltage for pin {}", name(k)).into())) };
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for n in 1..=slots {
            let t = (n as f64 - 0.02) * slot;
            let (a, b) = (at(&p.x, yv, t), at(&live.t, &yl.values, t));
            (lo, hi) = (lo.min(a), hi.max(a));
            let e = if a.is_finite() && b.is_finite() { (a - b).abs() / (high - low) } else { f64::INFINITY };
            d.samples += 1;
            if e > d.err {
                d.err = e;
                d.worst = format!("pin {} at {t:.3e} s: {a:.3} V in the vendor model, {b:.3} V live", name(k));
            }
        }
        d.moved += (hi - lo > 0.1 * (high - low)) as usize;
    }
    Ok(Ok(d))
}

/// The record on the same bench in the live engine.
fn live_run(net: &Network, load: &dyn Fn(usize) -> (Option<usize>, f64, f64), pts: &[Vec<(f64, f64)>], stop: f64, step: f64) -> Result<bs_engine::types::Waves, FitError> {
    let (mut parts, mut labels): (Vec<Value>, Vec<Value>) = (vec![], vec![]);
    let mut x = 0;
    let mut place = |id: String, ty: &str, nets: Vec<String>, p: Value| {
        let mut pins = vec![];
        for n in &nets {
            x += 2;
            let pt = json!([x, 0]);
            if n == "0" {
                parts.push(json!({"id": format!("G{x}"), "type": "gnd", "pins": [pt.clone()]}));
            } else {
                labels.push(json!({"name": n, "at": pt.clone()}));
            }
            pins.push(pt);
        }
        parts.push(json!({"id": id, "type": ty, "pins": pins, "p": p}));
    };
    for k in 0..net.npins {
        let (i, v, r) = load(k);
        match i {
            Some(i) => place(format!("V{k}"), "vpwl", vec![format!("S{k}"), "0".into()], json!({ "points": pts[i] })),
            None => place(format!("V{k}"), "vdc", vec![format!("S{k}"), "0".into()], json!({ "v": v })),
        }
        place(format!("R{k}"), "res", vec![format!("S{k}"), format!("Q{k}")], json!({ "r": r }));
    }
    let pinout: Vec<String> = (0..net.npins).map(|k| format!("P{k}:l")).collect();
    place("U".into(), "subckt", (0..net.npins).map(|k| format!("Q{k}")).collect(), json!({"pinout": pinout.join(" "), "model": "EQUIV", "equiv": equiv_value(net)}));
    let doc = json!({"bsc": 1, "name": "digital network", "parts": parts, "wires": [], "labels": labels});
    let first = |d: Vec<bs_engine::Diag>| d.first().map(|d| d.message.chars().take(140).collect::<String>()).unwrap_or_default();
    let c = bs_engine::load(&doc.to_string()).map_err(|d| format!("the live engine refuses the record: {}", first(d)))?;
    bs_engine::analysis::tran(&c, stop, step).map_err(|d| format!("the live engine does not run the input pulses: {}", first(d)).into())
}

#[cfg(test)]
mod tests {
    use super::super::network::{engine_smoke, spice_subckt, translate};
    use super::*;
    use crate::deck::Deck;

    fn deck(text: &str) -> Deck {
        let mut d = Deck::default();
        for l in text.lines() {
            d.push(l, None);
        }
        d
    }

    /// The text the converter writes for a PSpice inverter (7404): bridges, an input level against the ground and an
    /// output stage as a B source.
    const INV: &str = ".subckt INV 1A 1Y\nabso1 [bsd1_1Y] [bsa1_d] dac01\nbbso1 0 1y I=(v(bsa1_d)*(3.6-v(1y))/72.7+(1-v(bsa1_d))*(0-v(1y))/60.6)\nbbsi2 bsa2_n 0 V=v(1a)\nabsi2 [bsa2_n] [bsd_in2_1a] adc2\n.model adc2 adc_bridge(in_low=1.4 in_high=1.4 rise_delay=1e-12 fall_delay=1e-12)\naU1 bsd_in2_1a bsd1_1Y u1m\n.model u1m d_inverter(rise_delay=1.2e-8 fall_delay=8e-9)\n.model dac01 dac_bridge(out_low=0 out_high=1 out_undef=0.5 t_rise=1e-10 t_fall=1e-10)\n.ends\n";

    #[test]
    fn a_converted_inverter_becomes_one_digital_part_and_goes_back_as_the_same_cells() {
        let n = translate(&deck(INV), "INV", "logic").unwrap();
        let u: Vec<_> = n.units.iter().filter(|u| u.ty == "dnet").collect();
        assert_eq!(u.len(), 1);
        let net = u[0].p["net"].as_str().unwrap();
        assert_eq!(net, "dac 0 0 0e0 1e0 5e-1 1e-10 1e-10;adc 1 1 1.4e0 1.4e0 1e-12 1e-12;inv 1 > 0 1.2e-8 8e-9");
        let s = spice_subckt(&n, "x").join("\n");
        assert!(s.contains("d_inverter(rise_delay=1.2e-8 fall_delay=8e-9)") && s.contains("adc_bridge(in_low=1.4e0 in_high=1.4e0"), "{s}");
        assert_eq!(sides(&n), Sides { reads: vec![0], drives: vec![1] });
        engine_smoke(&n, &["1A".into(), "1Y".into()]).unwrap();
    }

    #[test]
    fn the_pulses_reach_every_input_of_a_wide_gate() {
        for n in [1, 2, 11, 40] {
            let mut level = vec![false; n];
            let (mut and, mut or) = (vec![false; n], vec![false; n]);
            for i in pulse_order(n) {
                level[i] = !level[i];
                let high = level.iter().filter(|&&x| x).count();
                and[i] |= high == n - 1 && !level[i];
                or[i] |= high == 1 && level[i];
            }
            assert!(and.iter().all(|&x| x) && or.iter().all(|&x| x), "{n} inputs");
        }
    }

    /// A gate output read back on its own pin (74LS148): 3.3 V behind 20 Ohm, at most 20 mA, as ngspice's bridge measures.
    #[test]
    fn a_pin_that_is_driven_and_read_is_a_limited_output() {
        let n = translate(&deck(".subckt G A Y Z\na1 A Y b\na2 Y Z b\n.model b d_buffer(rise_delay=10n fall_delay=10n)\n.ends\n"), "G", "logic").unwrap();
        let names = ["A".to_string(), "Y".to_string(), "Z".to_string()];
        engine_smoke(&n, &names).unwrap();
        let equiv = equiv_value(&n);
        for (load, want) in [(1e6, 3.3), (200.0, 3.0), (100.0, 2.0)] {
            let doc = json!({"bsc": 1, "name": "t", "parts": [
                {"id": "V1", "type": "vdc", "pins": [[0, 0], [0, 4]], "p": {"v": 3}}, {"id": "G1", "type": "gnd", "pins": [[0, 4]]},
                {"id": "U1", "type": "subckt", "pins": [[0, 0], [8, 0], [8, 2]], "p": {"pinout": "A:l Y:r Z:r", "model": "G", "equiv": equiv}},
                {"id": "R1", "type": "res", "pins": [[8, 0], [8, 8]], "p": {"r": load}}, {"id": "G2", "type": "gnd", "pins": [[8, 8]]},
                {"id": "R2", "type": "res", "pins": [[8, 2], [12, 8]], "p": {"r": 1000}}, {"id": "G3", "type": "gnd", "pins": [[12, 8]]}],
                "wires": [], "labels": [{"name": "Y", "at": [8, 0]}, {"name": "Z", "at": [8, 2]}]});
            let c = bs_engine::load(&doc.to_string()).unwrap();
            let op = bs_engine::analysis::op(&c).unwrap();
            let v = |n: &str| op.node_v[c.nets.iter().position(|x| x.name == n).unwrap()];
            assert!((v("Y") - want).abs() < 1e-3 && (v("Z") - 3.3).abs() < 1e-3, "{load}: {} {}", v("Y"), v("Z"));
        }
    }

    /// ngspice's bridge gives current at a high level and takes it at a low one, never the other way (measured from -4 to 8 V).
    #[test]
    fn a_driven_and_read_pin_only_gives_current_when_high_and_only_takes_it_when_low() {
        use bs_engine::devices::bsrc::{eval, Prog};
        let prog = Prog::compile(BIDI_I, 4, 0).unwrap();
        let i = |pin: f64, level: f64| eval(&prog, &[pin, level], 0.0, &mut [0.0; 2], &mut vec![], &mut vec![]);
        for (pin, level, want) in [(-3.0, 3.3, -0.02), (3.1, 3.3, -0.01), (3.7, 3.3, 0.0), (8.0, 3.3, 0.0), (-4.0, 0.0, 0.0), (0.1, 0.0, 0.005), (5.0, 0.0, 0.02), (1.75, 1.65, 0.005), (1.55, 1.65, -0.005)] {
            assert!((i(pin, level) - want).abs() < 1e-9, "{pin} V at level {level}: {}", i(pin, level));
        }
    }

    /// The outputs of a latch (54279) are read by its own gates. ngspice drives such a pin only in a transient, so a DC sweep of it
    /// has no current in the vendor model; and no point of a sweep may lie on the 1.65 V an input switches at.
    #[test]
    fn a_latch_output_is_compared_where_ngspice_drives_it() {
        bs_ngspice::require_ngspice!();
        let d = deck(".subckt LAT RB SB Q P\na1 [RB Q] P g\na2 [SB P] Q g\n.model g d_nand(rise_delay=12n fall_delay=15n)\n.ends\n");
        let n = translate(&d, "LAT", "logic").unwrap();
        let mut rig = PinRig { deck: &d, mode: crate::ng::Mode::Ltpsa, model: "LAT".into(), nodes: vec!["0".into(); 4], timeout: std::time::Duration::from_secs(30), dead: false, params: vec![], gentle: false };
        let c = super::super::network::check(&mut rig, &n, 1e9, false, 30.0, None).unwrap();
        assert!(c.dc < 0.01 && c.ac < 0.02 && c.ramps > 0, "{c:?}");
    }

    /// An ECL gate as the converter writes it (100107): inputs at -1.29 V from VCC, outputs -0.9 V and -1.75 V. At 0 and 5 V nothing moves.
    #[test]
    fn an_ecl_gate_is_driven_at_its_own_levels() {
        bs_ngspice::require_ngspice!();
        let text = ".subckt E A B Q\nbi1 n1 0 V=v(a)-v(vc)\nai1 [n1] [da] ad\nbi2 n2 0 V=v(b)-v(vc)\nai2 [n2] [db] ad\nag [da db] dq g\nao [dq] [qd] dc\nbo 0 q I=(v(qd)*((v(vc)+(-0.9))-v(q))/6+(1-v(qd))*((v(vc)+(-1.75))-v(q))/100)\nvc vc 0 DC 0\n.model ad adc_bridge(in_low=-1.29 in_high=-1.29 rise_delay=1e-12 fall_delay=1e-12)\n.model dc dac_bridge(out_low=0 out_high=1 out_undef=0.5 t_rise=1e-10 t_fall=1e-10)\n.model g d_nor(rise_delay=1n fall_delay=1n)\n.ends\n";
        let d = deck(text);
        let names = ["A", "B", "Q"].map(String::from);
        for (t, right) in [(text.to_string(), true), (text.replace("d_nor", "d_nand"), false), (text.replace("-0.9)", "-0.95)"), false)] {
            let n = translate(&deck(&t), "E", "logic").unwrap();
            let mut rig = PinRig { deck: &d, mode: crate::ng::Mode::Native, model: "E".into(), nodes: vec!["0".into(); 3], timeout: std::time::Duration::from_secs(60), dead: false, params: vec![], gentle: false };
            let r = drive_check(&mut rig, &n, &names).unwrap_or_else(|e| panic!("{}", e.message)).unwrap_or_else(|e| panic!("{e}"));
            assert_eq!((r.levels, r.moved), ((-1.75, -0.9), 1), "{r:?}");
            assert_eq!(r.err < 0.02, right, "{r:?}");
        }
    }

    #[test]
    fn a_digital_port_on_a_pin_gets_ngspices_own_bridge() {
        // 5405-style: gates straight on the box pins, inverted and open ports
        let d = deck(".subckt G A B Y\na1 [A ~B] w g\na2 w null null null Y null ff\n.model g d_and(rise_delay=5n fall_delay=6n)\n.model ff d_dlatch\n.ends\n");
        let n = translate(&d, "G", "logic").unwrap();
        let net = n.units[0].p["net"].as_str().unwrap();
        assert!(net.starts_with("and 0 ~1 > 2 5e-9 6e-9;dlat 2 - - - > 3 - 1e-9 1e-9 1e-9 1e-9 0e0 1e-9 1e-9;"), "{net}");
        assert!(net.contains("adc 0 0 1.65 1.65 1e-9 1e-9") && net.contains("dac 3 2 0 3.3 1.65 1e-9 1e-9"), "{net}");
        // a pin that is driven and read, and a cell without a live part, are refused by name
        let e = translate(&deck(".subckt G A EN Y Z\na1 A EN Y t\na2 Y Z b\n.model t d_tristate\n.model b d_buffer\n.ends\n"), "G", "logic").unwrap_err();
        assert!(e.contains("bidirectional"), "{e}");
        let e = translate(&deck(".subckt G A Y\na1 A Y b\n.model b d_state\n.ends\n"), "G", "logic").unwrap_err();
        assert!(e.contains("A cards have no live part"), "{e}");
    }
}
