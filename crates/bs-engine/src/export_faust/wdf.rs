//! The Faust export's `wdf` method: the circuit as a wave digital filter written with `wdmodels.lib`, for
//! series-parallel circuits with one input source and at most one nonlinearity, a diode or diodes between the same
//! two nodes, at the root (docs/FAUST_EXPORT.md, "Method wdf").
//!
//! The network seen from the root's two nodes is reduced by series and parallel steps into a tree of `wd.series` and
//! `wd.parallel` adaptors over resistors, capacitors and inductors. The input source sits in the tree as a
//! `wd.seriesVoltage`, or is the root (`wd.u_voltage`) when the circuit has no diode. The diodes are a root of the
//! program's own (`dioderoot`), solved in closed form by the Wright omega function as the dk method's `omega` solver
//! solves them. Each output is the voltage across a leaf: the element already between its two nets, or a probe of
//! 1e12 ohms added for it. [`WdfModel::run`] computes in Rust what the program computes, with the formulas of
//! `wdmodels.lib`.

use super::dk::{OmegaPort, PortDiode, E};
use super::Control;
use crate::analysis::SimOptions;
use crate::circuit::Circuit;
use crate::diag::Diag;

/// The resistance of a probe leaf (ohms): it loads its node by 1e-12 S.
pub const PROBE_R: f64 = 1e12;

/// One node of the tree. A leaf's port voltage is the voltage across its element; `Series` and `SerV` give their parent
/// minus the sum of their children's port voltages (and the source's), `Parallel` the common one (`wdmodels.lib`).
#[derive(Clone, Debug)]
pub enum WNode {
    R { r: E, part: String },
    C { c: f64, part: String },
    L { l: f64, part: String },
    Series(usize, usize),
    Parallel(usize, usize),
    /// the input source in series with `child`: KVL v0 + v_child + sign u = 0
    SerV { child: usize, sign: f64 },
}

/// The unadapted root.
#[derive(Clone, Debug)]
pub enum WRoot {
    /// the input source: its port voltage is `sign u`
    Source { sign: f64 },
    /// the diodes, as the omega solver takes them, along the tree's port voltage
    Diode { port: OmegaPort, ids: String },
}

/// A circuit as a wave digital filter.
#[derive(Clone, Debug)]
pub struct WdfModel {
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    /// the live controls, sliders of the program (the resistances of `R` leaves are expressions of them)
    pub controls: Vec<Control>,
    pub nodes: Vec<WNode>,
    pub top: usize,
    pub root: WRoot,
    /// each output: its leaf and the sign from the leaf's port voltage to the output voltage
    pub outs: Vec<(usize, f64)>,
    /// the outputs that took a probe leaf
    pub probes: Vec<String>,
    /// model features the diodes' law leaves out, "D1: its breakdown at 100 V"
    pub ignored: Vec<String>,
    /// DC values (0: the method takes circuits at rest)
    pub u_op: Vec<f64>,
    pub y_op: Vec<f64>,
}

fn bad(m: impl Into<String>, fix: impl Into<String>) -> Vec<Diag> {
    vec![Diag::error(crate::diag::codes::E_PARAM, m, fix)]
}

/// An edge of the network while it is reduced: the subtree between nets `a` and `b`, whose port voltage is
/// `sigma (V(a) - V(b))`, or the input source with V(a) - V(b) = u.
#[derive(Clone, Copy, Debug)]
enum Item {
    Node(usize, f64),
    Src,
}

struct Builder {
    nodes: Vec<WNode>,
    /// the sign of each leaf's output (outputs only)
    sign: Vec<f64>,
}

impl Builder {
    fn push(&mut self, n: WNode) -> usize {
        self.nodes.push(n);
        self.sign.push(1.0);
        self.nodes.len() - 1
    }
    /// The subtree connected the other way round: a linear one-port with its sources negated gives its parent the same
    /// port voltage negated, and every voltage inside it is the negative of the model's.
    fn flip(&mut self, i: usize) {
        self.sign[i] = -self.sign[i];
        match self.nodes[i].clone() {
            WNode::Series(a, b) | WNode::Parallel(a, b) => {
                self.flip(a);
                self.flip(b);
            }
            WNode::SerV { child, sign } => {
                self.nodes[i] = WNode::SerV { child, sign: -sign };
                self.flip(child);
            }
            _ => {}
        }
    }
}

/// Builds the wave digital filter of a circuit: `inputs` (one source), `outputs` (nets, `OUT` or `OUT,REF`), the live
/// controls (pots and resistors, as in the dk method).
pub fn build(c: &Circuit, inputs: &[String], outputs: &[String], controls: &[Control]) -> Result<WdfModel, Vec<Diag>> {
    let fix = "Use the dk method.";
    if inputs.len() != 1 {
        return Err(bad(format!("The wdf method takes one input source, and the export has {}.", inputs.len()), "Name one input source, or use the dk method."));
    }
    let src = c.part(&inputs[0]).ok_or_else(|| bad(format!("There is no source {} in the circuit.", inputs[0]), "Name the input source by its id."))?;
    if src.num("r", 0.0) != 0.0 || src.num("rs", 0.0) != 0.0 {
        return Err(bad(format!("{} has an internal resistance: the wdf method takes an ideal input source.", src.id), "Set its internal resistance to 0, or put a resistor in series."));
    }
    let mut b = Builder { nodes: Vec::new(), sign: Vec::new() };
    let mut edges: Vec<(usize, usize, Item)> = Vec::new();
    let mut diodes: Vec<(usize, usize, PortDiode, f64)> = Vec::new();
    let mut ignored = Vec::new();
    let mut other = Vec::new();
    let mut next_net = c.parts.iter().flat_map(|p| p.nets.iter().copied()).max().unwrap_or(0) + 1;
    for p in &c.parts {
        if p.id == src.id {
            edges.push((p.nets[0], p.nets[1], Item::Src));
            continue;
        }
        match p.kind.as_str() {
            "probe" | "label" | "gnd" => {}
            "res" | "pot" | "pot_dual" => {
                let live = controls.iter().position(|k| k.part == p.id);
                let x = match live {
                    Some(ci) => super::dk::var(ci),
                    None => super::dk::k(if p.kind == "res" { p.num("r", 1000.0) } else { p.num("pos", 0.5).clamp(0.0, 1.0) }),
                };
                for (na, nb, e) in super::dk::var_resistors(p, x) {
                    let i = b.push(WNode::R { r: e, part: p.id.clone() });
                    edges.push((na, nb, Item::Node(i, 1.0)));
                }
            }
            "cap" => {
                if p.num("esr", 0.0) != 0.0 || p.num("esl", 0.0) != 0.0 {
                    other.push(format!("{} (ESR or ESL)", p.id));
                    continue;
                }
                let i = b.push(WNode::C { c: crate::devices::passive_x::cap_value(p), part: p.id.clone() });
                edges.push((p.nets[0], p.nets[1], Item::Node(i, 1.0)));
            }
            "ind" => {
                if p.num("dcr", 0.0) != 0.0 || p.num("cp", 0.0) != 0.0 || p.num("rp", f64::INFINITY).is_finite() {
                    other.push(format!("{} (DCR, Cp or Rp)", p.id));
                    continue;
                }
                let i = b.push(WNode::L { l: p.num("l", 1e-3), part: p.id.clone() });
                edges.push((p.nets[0], p.nets[1], Item::Node(i, 1.0)));
            }
            "diode" | "led" => {
                let d = crate::devices::semi::Diode::new(p, p.kind == "led");
                let m = d.dk();
                let (mut a, k) = (m.a, m.k);
                if m.rs > 0.0 {
                    // the series resistance in the tree, the junction at the root
                    let i = b.push(WNode::R { r: super::dk::k(m.rs), part: format!("{} RS", p.id) });
                    edges.push((a, next_net, Item::Node(i, 1.0)));
                    a = next_net;
                    next_net += 1;
                }
                diodes.push((a, k, PortDiode { id: p.id.clone(), is: m.is, vte: m.vte, bv: m.bv, vtb: m.vtebrk, o: 1.0 }, m.rs));
            }
            _ if crate::devices::part_is_linear(p) && p.nets.len() < 2 => {}
            _ => other.push(format!("{} ({})", p.id, p.kind)),
        }
    }
    if !other.is_empty() {
        return Err(bad(
            format!("The wdf method takes resistors, pots, capacitors, inductors, the input source and diodes between two nodes, and this circuit also has {}.", other.join(", ")),
            fix,
        ));
    }
    // the circuit at rest: no DC anywhere
    let so = SimOptions::for_circuit(c);
    let mut eng = crate::analysis::engine_for(c, &so)?;
    eng.op().map_err(|d| vec![d])?;
    if let Some(i) = (1..eng.x.len()).find(|&i| eng.x[i].abs() > 1e-9 && i < eng.unk.len()) {
        return Err(bad(
            format!("The wdf method starts the circuit at rest, and this one has a DC operating point ({} at {} V).", eng.unk_name(i), super::fnum((eng.x[i] * 1e6).round() / 1e6)),
            "Use the dk method, which starts at the operating point.",
        ));
    }

    // the root: the diodes (all between the same two nets), else the input source
    let (s, t, root_ids) = match diodes.first() {
        Some(&(a, k, _, _)) => {
            if let Some(d) = diodes.iter().find(|d| !((d.0, d.1) == (a, k) || (d.0, d.1) == (k, a))) {
                return Err(bad(format!("The wdf method takes one nonlinear part, the diodes between two nodes, and {} sits elsewhere.", d.2.id), fix));
            }
            if diodes.len() > 1 && diodes.iter().any(|d| d.3 > 0.0) {
                return Err(bad("The wdf method takes several diodes between two nodes only without a series resistance (RS).", fix));
            }
            (a, k, diodes.iter().map(|d| d.2.id.clone()).collect::<Vec<_>>().join("+"))
        }
        None => (src.nets[0], src.nets[1], String::new()),
    };
    if diodes.is_empty() {
        edges.retain(|e| !matches!(e.2, Item::Src));
    }

    // the outputs: a leaf already between the two nets, or a probe
    let mut outs = Vec::new();
    let mut probes = Vec::new();
    for name in outputs {
        let (on, oref) = crate::noise::split_output_in(c, name);
        let na = crate::noise::net_index(c, &on).ok_or_else(|| bad(format!("There is no net {on} in the circuit."), "Name a labelled net or a probe."))?;
        let nb = match &oref {
            Some(r) => crate::noise::net_index(c, r).ok_or_else(|| bad(format!("There is no net {r} in the circuit."), "Name a labelled net, or leave the reference out."))?,
            None => 0,
        };
        let found = edges.iter().find_map(|&(x, y, it)| match it {
            Item::Node(i, _) if !outs.iter().any(|o: &(usize, f64)| o.0 == i) && matches!(b.nodes[i], WNode::R { .. } | WNode::C { .. } | WNode::L { .. }) => {
                if (x, y) == (na, nb) {
                    Some((i, 1.0))
                } else if (x, y) == (nb, na) {
                    Some((i, -1.0))
                } else {
                    None
                }
            }
            _ => None,
        });
        match found {
            Some(o) => outs.push(o),
            None => {
                let i = b.push(WNode::R { r: super::dk::k(PROBE_R), part: format!("probe {name}") });
                edges.push((na, nb, Item::Node(i, 1.0)));
                outs.push((i, 1.0));
                probes.push(name.clone());
            }
        }
    }

    // series and parallel reduction down to one edge between s and t
    let not_sp = || bad(
        "The circuit is not series-parallel from the root (the diodes, or the input source): the wdf method needs every part to reduce to series and parallel connections.",
        "Use the dk method (a bridge, an op-amp or a second nonlinearity needs it).",
    );
    loop {
        if edges.len() == 1 && ((edges[0].0, edges[0].1) == (s, t) || (edges[0].0, edges[0].1) == (t, s)) {
            break;
        }
        let mut changed = false;
        // self loops carry nothing
        edges.retain(|e| e.0 != e.1 || matches!(e.2, Item::Node(i, _) if outs.iter().any(|o| o.0 == i)));
        // parallel
        'par: for i in 0..edges.len() {
            for j in i + 1..edges.len() {
                let (e1, e2) = (edges[i], edges[j]);
                let same = (e1.0, e1.1) == (e2.0, e2.1);
                if !(same || (e1.0, e1.1) == (e2.1, e2.0)) {
                    continue;
                }
                let (Item::Node(n1, s1), Item::Node(n2, s2)) = (e1.2, e2.2) else {
                    return Err(bad(format!("The input source {} is in parallel with other parts: the wdf method needs it in series with the rest of its branch, or as the root.", src.id), fix));
                };
                let mut s2 = if same { s2 } else { -s2 };
                if s2 != s1 {
                    b.flip(n2);
                    s2 = -s2;
                }
                debug_assert_eq!(s1, s2);
                let n = b.push(WNode::Parallel(n1, n2));
                edges[i] = (e1.0, e1.1, Item::Node(n, s1));
                edges.remove(j);
                changed = true;
                break 'par;
            }
        }
        if changed {
            continue;
        }
        // series: a net other than s and t that two edges meet at; a dangling edge is dropped
        let mut deg = std::collections::HashMap::new();
        for e in &edges {
            *deg.entry(e.0).or_insert(0usize) += 1;
            *deg.entry(e.1).or_insert(0usize) += 1;
        }
        if let Some((&m, _)) = deg.iter().find(|&(&m, &d)| d == 1 && m != s && m != t) {
            let i = edges.iter().position(|e| e.0 == m || e.1 == m).unwrap();
            let carries = match edges[i].2 {
                Item::Src => true,
                Item::Node(n, _) => leaves_of(&b.nodes, n).iter().any(|l| outs.iter().any(|o| o.0 == *l)),
            };
            if carries {
                return Err(not_sp());
            }
            edges.remove(i);
            continue;
        }
        let Some((&m, _)) = deg.iter().filter(|&(&m, &d)| d == 2 && m != s && m != t).min_by_key(|&(&m, _)| m) else {
            return Err(not_sp());
        };
        let ix: Vec<usize> = (0..edges.len()).filter(|&i| edges[i].0 == m || edges[i].1 == m).collect();
        let (e1, e2) = (edges[ix[0]], edges[ix[1]]);
        let x = if e1.0 == m { e1.1 } else { e1.0 };
        let y = if e2.0 == m { e2.1 } else { e2.0 };
        // along the path x -> m -> y
        let along1 = e1.0 == x;
        let along2 = e2.0 == m;
        let item = match (e1.2, e2.2) {
            (Item::Node(n1, s1), Item::Node(n2, s2)) => {
                let s1p = if along1 { s1 } else { -s1 };
                let mut s2p = if along2 { s2 } else { -s2 };
                if s2p != s1p {
                    b.flip(n2);
                    s2p = -s2p;
                }
                debug_assert_eq!(s1p, s2p);
                Item::Node(b.push(WNode::Series(n1, n2)), -s1p)
            }
            (Item::Node(n1, s1), Item::Src) => {
                let s1p = if along1 { s1 } else { -s1 };
                let ss = if along2 { 1.0 } else { -1.0 };
                Item::Node(b.push(WNode::SerV { child: n1, sign: s1p * ss }), -s1p)
            }
            (Item::Src, Item::Node(n2, s2)) => {
                let s2p = if along2 { s2 } else { -s2 };
                let ss = if along1 { 1.0 } else { -1.0 };
                Item::Node(b.push(WNode::SerV { child: n2, sign: s2p * ss }), -s2p)
            }
            (Item::Src, Item::Src) => return Err(not_sp()),
        };
        edges.remove(ix[1]);
        edges[ix[0]] = (x, y, item);
    }
    let (top, mut sigma) = match edges[0].2 {
        Item::Node(n, sg) => (n, if (edges[0].0, edges[0].1) == (s, t) { sg } else { -sg }),
        Item::Src => return Err(not_sp()),
    };
    // diodes that all face against the tree's port voltage: the tree the other way round
    if !diodes.is_empty() && diodes.iter().all(|d| if (d.0, d.1) == (s, t) { sigma < 0.0 } else { sigma > 0.0 }) {
        b.flip(top);
        sigma = -sigma;
    }

    let root = if diodes.is_empty() {
        WRoot::Source { sign: sigma }
    } else {
        // the tree's port voltage is sigma V(s, t): the diodes along it
        let dirs: Vec<PortDiode> = diodes.iter().map(|d| PortDiode { o: if (d.0, d.1) == (s, t) { sigma } else { -sigma }, ..d.2.clone() }).collect();
        let port = omega_port(&dirs, &mut ignored)?;
        WRoot::Diode { port, ids: root_ids }
    };
    let outs = outs.into_iter().map(|(i, sg)| (i, sg * b.sign[i])).collect();
    Ok(WdfModel {
        inputs: inputs.to_vec(),
        outputs: outputs.to_vec(),
        controls: controls.to_vec(),
        nodes: b.nodes,
        top,
        root,
        outs,
        probes,
        ignored,
        u_op: vec![0.0],
        y_op: vec![0.0; outputs.len()],
    })
}

/// The diodes by direction along the port, as the dk method's omega solver groups them.
fn omega_port(ds: &[PortDiode], ignored: &mut Vec<String>) -> Result<OmegaPort, Vec<Diag>> {
    let fix = "Use the dk method.";
    let mut dirs = Vec::new();
    for o in [1.0, -1.0] {
        let g: Vec<&PortDiode> = ds.iter().filter(|d| d.o == o).collect();
        let Some(first) = g.first() else { continue };
        if let Some(d) = g.iter().find(|d| (d.vte - first.vte).abs() > 1e-12 * first.vte) {
            return Err(bad(format!("The wdf method needs the diodes that face the same way to share N and the temperature, and {} and {} differ.", first.id, d.id), fix));
        }
        dirs.push((o, (g.iter().map(|d| d.is).sum::<f64>(), first.vte)));
    }
    let both = dirs.len() == 2;
    for d in ds {
        match d.bv {
            Some(bv) if !both && bv < super::dk::OMEGA_BV => return Err(bad(format!("The wdf method leaves out breakdown, and {} breaks down at {} V.", d.id, super::short(bv)), fix)),
            Some(bv) if !both => ignored.push(format!("{}: its breakdown at {} V (wdf method)", d.id, super::short(bv))),
            _ => {}
        }
    }
    let fwd = dirs.iter().find(|d| d.0 > 0.0).map(|d| d.1).expect("a diode along the port");
    let rev = dirs.iter().find(|d| d.0 < 0.0).map(|d| d.1);
    Ok(OmegaPort { fwd, rev, gmin: super::dk::GMIN * ds.len() as f64 })
}

/// The leaves under node `i`.
fn leaves_of(nodes: &[WNode], i: usize) -> Vec<usize> {
    match &nodes[i] {
        WNode::Series(a, b) | WNode::Parallel(a, b) => {
            let mut v = leaves_of(nodes, *a);
            v.extend(leaves_of(nodes, *b));
            v
        }
        WNode::SerV { child, .. } => leaves_of(nodes, *child),
        _ => vec![i],
    }
}

/// The port voltage of the diode root for the incident wave `a` and the tree's port resistance `r`: v + r q(v) = a.
fn diode_v(port: &OmegaPort, a: f64, r: f64) -> f64 {
    port.at(a, -r)
}

impl WdfModel {
    /// The port resistance of each node at the sample rate `sr` and the control values `theta`.
    fn resistances(&self, sr: f64, theta: &[f64]) -> Vec<f64> {
        let t = 1.0 / sr;
        let mut r = vec![0.0; self.nodes.len()];
        // children come before their parents in `nodes`
        for (i, n) in self.nodes.iter().enumerate() {
            r[i] = match n {
                WNode::R { r: e, .. } => super::dk::eval(e, theta),
                WNode::C { c, .. } => t / (2.0 * c),
                WNode::L { l, .. } => 2.0 * l / t,
                WNode::Series(a, b) => r[*a] + r[*b],
                WNode::Parallel(a, b) => 1.0 / (1.0 / r[*a] + 1.0 / r[*b]),
                WNode::SerV { child, .. } => r[*child],
            };
        }
        r
    }

    /// The outputs for the input `u` (one channel, volts) at `sr`, the controls at their values in the file.
    pub fn run(&self, sr: f64, u: &[Vec<f64>]) -> Vec<Vec<f64>> {
        let theta: Vec<f64> = self.controls.iter().map(|k| k.value).collect();
        self.run_at(sr, &theta, u)
    }

    /// [`WdfModel::run`] with the controls at `theta`.
    pub fn run_at(&self, sr: f64, theta: &[f64], u: &[Vec<f64>]) -> Vec<Vec<f64>> {
        let r = self.resistances(sr, theta);
        let len = u.first().map_or(0, |x| x.len());
        let nn = self.nodes.len();
        // the incident wave of each reactive leaf at the last sample
        let mut prev = vec![0.0; nn];
        let mut up = vec![0.0; nn];
        let mut down = vec![0.0; nn];
        let mut y = vec![vec![0.0; len]; self.outs.len()];
        for n in 0..len {
            let un = u[0][n];
            // up: each node's wave towards its parent
            for i in 0..nn {
                up[i] = match &self.nodes[i] {
                    WNode::R { .. } => 0.0,
                    WNode::C { .. } => prev[i],
                    WNode::L { .. } => -prev[i],
                    WNode::Series(a, b) => -up[*a] - up[*b],
                    WNode::Parallel(a, b) => up[*a] * r[*b] / (r[*a] + r[*b]) + up[*b] * r[*a] / (r[*a] + r[*b]),
                    WNode::SerV { child, sign } => -up[*child] - sign * un,
                };
            }
            // the root's wave down
            let a = up[self.top];
            down[self.top] = match &self.root {
                WRoot::Source { sign } => 2.0 * sign * un - a,
                WRoot::Diode { port, .. } => 2.0 * diode_v(port, a, r[self.top]) - a,
            };
            // down: from each parent to its children
            for i in (0..nn).rev() {
                let a0 = down[i];
                match &self.nodes[i] {
                    WNode::Series(p, q) => {
                        let (r1, r2) = (r[*p], r[*q]);
                        let (a1, a2) = (up[*p], up[*q]);
                        down[*p] = a0 * -r1 / (r1 + r2) + a1 * r2 / (r1 + r2) + a2 * -r1 / (r1 + r2);
                        down[*q] = a0 * -r2 / (r1 + r2) + a1 * -r2 / (r1 + r2) + a2 * r1 / (r1 + r2);
                    }
                    WNode::Parallel(p, q) => {
                        let (r1, r2) = (r[*p], r[*q]);
                        let (a1, a2) = (up[*p], up[*q]);
                        down[*p] = a0 + a1 * -r1 / (r1 + r2) + a2 * r1 / (r1 + r2);
                        down[*q] = a0 + a1 * r2 / (r1 + r2) + a2 * -r2 / (r1 + r2);
                    }
                    WNode::SerV { child, sign } => down[*child] = -a0 - sign * un,
                    _ => {}
                }
            }
            for (o, &(leaf, sg)) in self.outs.iter().enumerate() {
                // the leaf's port voltage, as its _Vout variant gives it: (a + b) / 2
                let a = down[leaf];
                let v = match &self.nodes[leaf] {
                    WNode::R { .. } => a * 0.5,
                    WNode::C { .. } => a * 0.5 + prev[leaf] * 0.5,
                    _ => a * 0.5 - prev[leaf] * 0.5,
                };
                y[o][n] = sg * v;
            }
            for i in 0..nn {
                if matches!(self.nodes[i], WNode::C { .. } | WNode::L { .. }) {
                    prev[i] = down[i];
                }
            }
        }
        y
    }

    /// The Faust program: the tree for `wd.buildtree`, the root, the sliders.
    pub fn faust(&self, head: &str) -> String {
        let mut t = String::from(head);
        wln!(t, "import(\"stdfaust.lib\");");
        wln!(t);
        let ctls: Vec<String> = (0..self.controls.len()).map(|i| format!("ctl{i}")).collect();
        if !self.controls.is_empty() {
            wln!(t, "// live controls (sliders), each starting at its value in the circuit file");
            for (ci, ct) in self.controls.iter().enumerate() {
                let (step, meta) = if ct.key == "pos" { (0.001, String::new()) } else { ((ct.max - ct.min) / 1000.0, format!(" [unit:ohm]{}", if ct.log && ct.min > 0.0 { " [scale:log]" } else { "" })) };
                wln!(t, "ctl{ci} = hslider(\"{}{meta}\", {}, {}, {}, {});", super::quoted(&ct.part), super::fnum(ct.value), super::fnum(ct.min), super::fnum(ct.max), super::fnum(step));
            }
            wln!(t);
        }
        if let WRoot::Diode { port, ids } = &self.root {
            super::dk::write_omega(&mut t);
            wln!(t, "// the root: {ids}, v + R q(v) = a solved in closed form (the diodes that conduct for the sign of a)");
            wln!(t, "dioderoot = case {{");
            wln!(t, "    (0) => b1");
            wln!(t, "    with {{");
            wln!(t, "        b1(R1, a1) = 2.0*v - a1");
            wln!(t, "        with {{");
            wln!(t, "            gom = 1.0 + R1*{};", super::fnum(port.gmin));
            wln!(t, "            oms(p, isat, vte, oth) = pp/gom - vte*omega(log(R1*isat/(gom*vte)) + pp/(gom*vte))");
            wln!(t, "            with {{");
            wln!(t, "                pp = p + R1*(isat - oth);");
            wln!(t, "            }};");
            let (is1, a1) = (super::fnum(port.fwd.0), super::fnum(port.fwd.1));
            let pv = "a1";
            let vexpr = match port.rev {
                None => format!("oms({pv}, {is1}, {a1}, 0.0)"),
                Some((is2, a2)) => {
                    let (is2, a2) = (super::fnum(is2), super::fnum(a2));
                    format!("select2({pv} >= 0.0, 0.0 - oms(0.0 - {pv}, {is2}, {a2}, {is1}), oms({pv}, {is1}, {a1}, {is2}))")
                }
            };
            wln!(t, "            v = {vexpr};");
            wln!(t, "        }};");
            wln!(t, "    }};");
            wln!(t, "    (1) => !, !;");
            wln!(t, "    (2) => 0;");
            wln!(t, "}};");
            wln!(t);
        }
        // the elements and adaptors, one definition each
        wln!(t, "// the circuit as a wave digital filter (wdmodels.lib), u0 the input source's voltage");
        wln!(t, "wdf(u0) = wd.buildtree(tree)");
        wln!(t, "with {{");
        let tree = self.tree_text(self.top);
        let rootdef = match &self.root {
            WRoot::Source { sign } => format!("wd.u_voltage(i, {})", signed(*sign, "u0")),
            WRoot::Diode { .. } => "dioderoot(i)".to_string(),
        };
        wln!(t, "    tree = rt : {};", paren(&tree));
        wln!(t, "    rt(i) = {rootdef};");
        let vout: Vec<usize> = self.outs.iter().map(|o| o.0).collect();
        for (i, n) in self.nodes.iter().enumerate() {
            let out = if vout.contains(&i) { "_Vout" } else { "" };
            let def = match n {
                WNode::R { r, part } => {
                    let live = super::dk::depends(r);
                    let rv = if live { format!("r{i}") } else { super::fnum(super::dk::eval(r, &[])) };
                    if live {
                        let (defs, outs) = super::dk::faust_scope(std::slice::from_ref(r), &ctls);
                        let mut f = String::new();
                        super::dk::write_fn(&mut f, &format!("r{i}"), &defs, &outs);
                        for line in f.lines() {
                            wln!(t, "    {line}");
                        }
                    }
                    format!("wd.resistor{out}(i, {rv}); // {part}")
                }
                WNode::C { c, part } => format!("wd.capacitor{out}(i, {}); // {part}", super::fnum(*c)),
                WNode::L { l, part } => format!("wd.inductor{out}(i, {}); // {part}", super::fnum(*l)),
                WNode::Series(..) => "wd.series(i);".into(),
                WNode::Parallel(..) => "wd.parallel(i);".into(),
                WNode::SerV { sign, .. } => format!("wd.seriesVoltage(i, {}); // the input source", signed(*sign, "u0")),
            };
            wln!(t, "    n{i}(i) = {def}");
        }
        wln!(t, "}};");
        wln!(t);
        // buildtree gives the _Vout leaves in the order of the tree
        let order: Vec<usize> = self.vout_order(self.top);
        let ny = self.outs.len();
        let same = (0..ny).all(|o| order.get(o) == Some(&self.outs[o].0) && self.outs[o].1 == 1.0) && order.len() == ny;
        if same {
            wln!(t, "process = wdf;");
        } else {
            let sel: Vec<String> = self
                .outs
                .iter()
                .map(|&(leaf, sg)| {
                    let k = order.iter().position(|&x| x == leaf).unwrap();
                    let s = format!("ba.selector({k}, {})", order.len());
                    if sg < 0.0 {
                        format!("({s} : *(-1.0))")
                    } else {
                        s
                    }
                })
                .collect();
            wln!(t, "process = wdf <: {};", sel.join(", "));
        }
        t
    }

    fn tree_text(&self, i: usize) -> String {
        match &self.nodes[i] {
            WNode::Series(a, b) | WNode::Parallel(a, b) => format!("n{i} : ({}, {})", paren(&self.tree_text(*a)), paren(&self.tree_text(*b))),
            WNode::SerV { child, .. } => format!("n{i} : {}", paren(&self.tree_text(*child))),
            _ => format!("n{i}"),
        }
    }

    /// The `_Vout` leaves in the order of the tree (the order of `wd.buildtree`'s outputs).
    fn vout_order(&self, i: usize) -> Vec<usize> {
        let mut v = Vec::new();
        for l in leaves_of(&self.nodes, i) {
            if self.outs.iter().any(|o| o.0 == l) && !v.contains(&l) {
                v.push(l);
            }
        }
        v
    }
}

fn paren(s: &str) -> String {
    if s.contains(' ') {
        format!("({s})")
    } else {
        s.to_string()
    }
}

fn signed(sign: f64, x: &str) -> String {
    if sign < 0.0 {
        format!("(0.0 - {x})")
    } else {
        x.to_string()
    }
}
