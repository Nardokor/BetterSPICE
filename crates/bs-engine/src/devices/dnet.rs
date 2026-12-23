//! Digital network `dnet`: the gates, latches and flip-flops of a vendor logic model as one part.
//!
//! A logic chip's vendor model is a set of digital cells between analog-to-digital and digital-to-analog bridges. This
//! part runs that set event by event on its own digital nodes (values 0, 1 and unknown; strengths strong, resistive and
//! released), so a chip of a hundred gates adds no unknowns to the matrix. JS twin: `ui/src/engine/js/j6/dnet.ts`.
//!
//! Parameter `net`: one line per element, split by `;`. Digital nodes are numbers from 0, `~4` reads node 4 inverted,
//! `-` is an open port. Pins are numbers from 0. Times in s, levels in V. A missing time at the end of a line is 1 ns.
//!
//! | Line | Element |
//! |---|---|
//! | `adc PIN NODE low high rise fall` | input: 0 up to `low`, 1 from `high`, unknown between them. With `low` above `high` a Schmitt input: 1 from `low`, 0 down to `high`, held between them |
//! | `dac NODE PIN low high unknown trise tfall` | output: a source to ground at the level of the node's value |
//! | `and` `nand` `or` `nor` `xor` `xnor` `IN.. > OUT rise fall` | gate with any number of inputs |
//! | `buf` `inv` `IN > OUT rise fall` | buffer, inverter |
//! | `tri IN EN > OUT delay` | tri-state buffer: released while EN is not 1 |
//! | `oc IN > OUT open fall`, `oe IN > OUT rise open` | open collector, open emitter |
//! | `pu > OUT`, `pd > OUT` | resistive 1, resistive 0 |
//! | `dff D CLK S R > Q QN clk set reset ic rise fall` | flip-flop on the rising clock edge |
//! | `jkff J K CLK S R > ..`, `tff T CLK S R > ..`, `srff S R CLK S R > ..` | the same with JK, T and SR inputs |
//! | `dlat D EN S R > Q QN data en set reset ic rise fall` | transparent latch |
//! | `srlat S R EN S R > Q QN data en set reset ic rise fall` | gated SR latch |
//!
//! The rules are those of ngspice's XSPICE code models, measured on ngspice 47: set, reset, enable and clock act only at a
//! firm 1; set with reset gives unknown; an output moves after the delay of the input that moved it plus its own rise or
//! fall delay; a new output event removes the later ones still waiting; a bridge ramps with the slope of its full swing.
//! A line that does not read is refused with its text (`E_PARAM`).

use crate::circuit::Part;
use crate::device::{Device, DigitalValue, Edge, G2};
use crate::diag::{codes, Diag};
use crate::engine::{AcceptCtx, LoadCtx, Setup, States};

/// A digital value.
pub const L0: u8 = 0;
pub const L1: u8 = 1;
pub const LU: u8 = 2;

/// Drive strengths, the larger wins on a shared node.
const HIZ: u8 = 0;
const RESISTIVE: u8 = 1;
const STRONG: u8 = 2;

/// Output resistance of a bridge: ngspice's is an ideal source.
const ROUT: f64 = 1e-3;
/// Events this close to an accepted point count as at the point.
const T_TOL: f64 = 1e-11;
/// Events handled at one time point before the network is taken as a loop without delay.
const MAX_EVENTS: usize = 20_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cell {
    And,
    Nand,
    Or,
    Nor,
    Xor,
    Xnor,
    Buf,
    Inv,
    Tri,
    Oc,
    Oe,
    Pu,
    Pd,
    Dff,
    Jkff,
    Tff,
    Srff,
    Dlat,
    Srlat,
}

impl Cell {
    fn of(s: &str) -> Option<Cell> {
        Some(match s {
            "and" => Cell::And,
            "nand" => Cell::Nand,
            "or" => Cell::Or,
            "nor" => Cell::Nor,
            "xor" => Cell::Xor,
            "xnor" => Cell::Xnor,
            "buf" => Cell::Buf,
            "inv" => Cell::Inv,
            "tri" => Cell::Tri,
            "oc" => Cell::Oc,
            "oe" => Cell::Oe,
            "pu" => Cell::Pu,
            "pd" => Cell::Pd,
            "dff" => Cell::Dff,
            "jkff" => Cell::Jkff,
            "tff" => Cell::Tff,
            "srff" => Cell::Srff,
            "dlat" => Cell::Dlat,
            "srlat" => Cell::Srlat,
            _ => return None,
        })
    }
    /// (inputs, outputs, times and values) of a line; None = any number of inputs from 1.
    fn shape(self) -> (Option<usize>, usize, usize) {
        match self {
            Cell::And | Cell::Nand | Cell::Or | Cell::Nor | Cell::Xor | Cell::Xnor => (None, 1, 2),
            Cell::Buf | Cell::Inv | Cell::Oc | Cell::Oe => (Some(1), 1, 2),
            Cell::Tri => (Some(2), 1, 1),
            Cell::Pu | Cell::Pd => (Some(0), 1, 0),
            Cell::Dff | Cell::Tff => (Some(4), 2, 6),
            Cell::Jkff | Cell::Srff => (Some(5), 2, 6),
            Cell::Dlat => (Some(4), 2, 7),
            Cell::Srlat => (Some(5), 2, 7),
        }
    }
    fn stored(self) -> bool {
        matches!(self, Cell::Dff | Cell::Jkff | Cell::Tff | Cell::Srff | Cell::Dlat | Cell::Srlat)
    }
    fn clocked(self) -> bool {
        matches!(self, Cell::Dff | Cell::Jkff | Cell::Tff | Cell::Srff)
    }
}

/// An input port: the node (None = open) and whether it reads inverted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct In {
    pub node: Option<usize>,
    pub inv: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Gate {
    pub cell: Cell,
    pub ins: Vec<In>,
    pub outs: Vec<Option<usize>>,
    /// the numbers after the outputs, in the order of the table above
    pub t: Vec<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Adc {
    pub pin: usize,
    pub node: usize,
    pub lo: f64,
    pub hi: f64,
    pub rise: f64,
    pub fall: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Dac {
    pub node: usize,
    pub pin: usize,
    pub lo: f64,
    pub hi: f64,
    pub un: f64,
    pub rise: f64,
    pub fall: f64,
}

/// A read network.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Net {
    pub nodes: usize,
    pub gates: Vec<Gate>,
    pub adc: Vec<Adc>,
    pub dac: Vec<Dac>,
}

impl Net {
    /// Read the `net` parameter of a part with `npins` pins.
    pub fn parse(src: &str, npins: usize) -> Result<Net, String> {
        let mut n = Net::default();
        for line in src.split([';', '\n']).map(str::trim).filter(|l| !l.is_empty()) {
            n.line(line, npins).map_err(|e| format!("`{line}`: {e}"))?;
        }
        if n.dac.is_empty() && n.adc.is_empty() {
            return Err("it has no adc or dac line".into());
        }
        Ok(n)
    }

    fn line(&mut self, line: &str, npins: usize) -> Result<(), String> {
        let tok: Vec<&str> = line.split_whitespace().collect();
        let num = |s: &str| s.parse::<f64>().ok().filter(|v| v.is_finite()).ok_or_else(|| format!("{s} is not a number"));
        let nums = |v: &[&str]| v.iter().map(|s| num(s)).collect::<Result<Vec<f64>, String>>();
        let mut top = self.nodes;
        let mut node = |s: &str| -> Result<usize, String> {
            let k = s.parse::<usize>().ok().filter(|&k| k < 100_000).ok_or_else(|| format!("{s} is not a net"))?;
            top = top.max(k + 1);
            Ok(k)
        };
        let pin = |s: &str| s.parse::<usize>().ok().filter(|&k| k < npins).ok_or_else(|| format!("{s} is not a pin of the {npins}"));
        let time = |v: f64| if v >= 0.0 { Ok(v) } else { Err(format!("the time {v} is below 0")) };
        match tok[0] {
            "adc" => {
                if !(5..=7).contains(&tok.len()) {
                    return Err("adc needs PIN NET low high rise fall".into());
                }
                let v = nums(&tok[3..])?;
                let t = |k: usize| time(v.get(k).copied().unwrap_or(1e-9));
                self.adc.push(Adc { pin: pin(tok[1])?, node: node(tok[2])?, lo: v[0], hi: v[1], rise: t(2)?, fall: t(3)? });
            }
            "dac" => {
                if !(6..=8).contains(&tok.len()) {
                    return Err("dac needs NET PIN low high unknown trise tfall".into());
                }
                let v = nums(&tok[3..])?;
                let t = |k: usize| time(v.get(k).copied().unwrap_or(1e-9));
                self.dac.push(Dac { node: node(tok[1])?, pin: pin(tok[2])?, lo: v[0], hi: v[1], un: v[2], rise: t(3)?, fall: t(4)? });
            }
            c => {
                let cell = Cell::of(c).ok_or_else(|| format!("{c} is not an element"))?;
                let k = tok.iter().position(|t| *t == ">").ok_or("it has no >")?;
                let (ni, no, nt) = cell.shape();
                let ins = tok[1..k]
                    .iter()
                    .map(|s| {
                        let (inv, r) = s.strip_prefix('~').map_or((false, *s), |r| (true, r));
                        Ok(In { node: if r == "-" { None } else { Some(node(r)?) }, inv })
                    })
                    .collect::<Result<Vec<In>, String>>()?;
                if ni.map_or(ins.is_empty(), |n| n != ins.len()) {
                    return Err(format!("{c} has {} inputs", ins.len()));
                }
                let rest = &tok[k + 1..];
                if rest.len() < no || rest.len() > no + nt {
                    return Err(format!("{c} needs {no} outputs and up to {nt} numbers"));
                }
                let outs = rest[..no].iter().map(|s| if *s == "-" { Ok(None) } else { node(s).map(Some) }).collect::<Result<Vec<_>, String>>()?;
                let mut t = nums(&rest[no..])?;
                while t.len() < nt {
                    // the start value of a stored bit is the third number from the end, 0 unless given
                    t.push(if cell.stored() && t.len() == nt - 3 { 0.0 } else { 1e-9 });
                }
                for v in &t {
                    time(*v)?;
                }
                self.gates.push(Gate { cell, ins, outs, t });
            }
        }
        self.nodes = top;
        Ok(())
    }
}

/// What a network does at its present time: the part of the device that an edit keeps.
#[derive(Clone, Debug, Default)]
struct Run {
    /// value of each node
    node: Vec<u8>,
    /// (value, strength) of each driver
    drv: Vec<(u8, u8)>,
    /// (value, strength) each driver was last told to take
    want: Vec<(u8, u8)>,
    /// stored bit of each gate
    mem: Vec<u8>,
    /// the inputs each gate saw last
    seen: Vec<Vec<u8>>,
    /// the value each input bridge reads at its pin
    raw: Vec<u8>,
    /// waiting events (time, driver, value, strength), unordered
    queue: Vec<(f64, usize, u8, u8)>,
    edge: Vec<Edge>,
    /// the transient has started: every gate was looked at once
    started: bool,
}

pub struct DNet {
    id: String,
    src: String,
    nets: Vec<usize>,
    net: Net,
    /// drivers of each node
    drivers: Vec<Vec<usize>>,
    /// gates that read each node
    readers: Vec<Vec<usize>>,
    /// node of each driver: the gates' outputs, then the input bridges
    dnode: Vec<Option<usize>>,
    /// first driver of each gate
    first: Vec<usize>,
    r: Run,
    g: Vec<G2>,
    t: f64,
    looped: bool,
    told: bool,
}

fn not(v: u8) -> u8 {
    match v {
        L0 => L1,
        L1 => L0,
        _ => LU,
    }
}

impl DNet {
    pub fn new(p: &Part) -> Result<DNet, Diag> {
        let bad = |m: String| Diag::error(codes::E_PARAM, format!("{} (dnet): {m}.", p.id), "Write net in the grammar of DEVICES.md, dnet.").with_parts([p.id.clone()]);
        let src = p.str("net").ok_or_else(|| bad("has no net".into()))?;
        let net = Net::parse(src, p.nets.len()).map_err(|m| bad(format!("the net does not read: {m}")))?;
        Ok(DNet::build(p.id.clone(), src.to_string(), p.nets.clone(), net))
    }

    fn build(id: String, src: String, nets: Vec<usize>, net: Net) -> DNet {
        let mut dnode = vec![];
        let mut first = vec![];
        for g in &net.gates {
            first.push(dnode.len());
            dnode.extend(g.outs.iter().copied());
        }
        dnode.extend(net.adc.iter().map(|a| Some(a.node)));
        let mut drivers = vec![vec![]; net.nodes];
        for (d, n) in dnode.iter().enumerate() {
            if let Some(n) = n {
                drivers[*n].push(d);
            }
        }
        let mut readers = vec![vec![]; net.nodes];
        for (k, g) in net.gates.iter().enumerate() {
            for n in g.ins.iter().filter_map(|i| i.node) {
                if readers[n].last() != Some(&k) {
                    readers[n].push(k);
                }
            }
        }
        let g = vec![G2::default(); net.dac.len()];
        let mut d = DNet { id, src, nets, net, drivers, readers, dnode, first, r: Run::default(), g, t: 0.0, looped: false, told: false };
        d.reset();
        d
    }

    /// The network before its first operating point: stored bits at their start value, everything else 0.
    fn reset(&mut self) {
        let nd = self.dnode.len();
        let mem: Vec<u8> = self.net.gates.iter().map(|g| if g.cell.stored() { ic(g) } else { L0 }).collect();
        self.r = Run {
            node: vec![L0; self.net.nodes],
            drv: vec![(L0, STRONG); nd],
            want: vec![(L0, STRONG); nd],
            seen: self.net.gates.iter().map(|g| vec![L0; g.ins.len()]).collect(),
            raw: vec![L0; self.net.adc.len()],
            queue: vec![],
            edge: self.net.dac.iter().map(|a| Edge::new(a.lo, 1e-9)).collect(),
            started: false,
            mem,
        };
    }

    fn read(&self, k: usize) -> Vec<u8> {
        self.net.gates[k]
            .ins
            .iter()
            .map(|i| {
                let v = i.node.map_or(L0, |n| self.r.node[n]);
                if i.inv && i.node.is_some() {
                    not(v)
                } else {
                    v
                }
            })
            .collect()
    }

    fn resolve(&self, n: usize) -> u8 {
        let mut best = 0;
        let mut v = L0;
        for (j, &d) in self.drivers[n].iter().enumerate() {
            let (x, s) = self.r.drv[d];
            if j == 0 || s > best {
                (best, v) = (s, x);
            } else if s == best && x != v {
                v = LU;
            }
        }
        v
    }

    /// The outputs of gate `k` for the inputs `i` after `was`: value, strength and delay of each. `dc`: no clock edge.
    fn eval(&self, k: usize, i: &[u8], was: &[u8], dc: bool) -> (Vec<(u8, u8, f64)>, u8) {
        let g = &self.net.gates[k];
        let mem = self.r.mem[k];
        let old = |o: usize| self.r.want[self.first[k] + o].0;
        // an unknown output takes the delay of the direction it leaves in
        let dir = |v: u8, o: usize, rise: f64, fall: f64| match v {
            L1 => rise,
            L0 => fall,
            _ if old(o) == L0 => rise,
            _ => fall,
        };
        let one = |v: u8| (vec![(v, STRONG, dir(v, 0, g.t[0], g.t[1]))], mem);
        let all = |zero: u8| {
            // AND over the inputs, with `zero` the value that decides alone (0 for AND, 1 for OR)
            if i.contains(&zero) {
                zero
            } else if i.contains(&LU) {
                LU
            } else {
                not(zero)
            }
        };
        let parity = || if i.contains(&LU) { LU } else { i.iter().fold(L0, |a, b| a ^ b) };
        match g.cell {
            Cell::And => one(all(L0)),
            Cell::Nand => one(not(all(L0))),
            Cell::Or => one(all(L1)),
            Cell::Nor => one(not(all(L1))),
            Cell::Xor => one(parity()),
            Cell::Xnor => one(not(parity())),
            Cell::Buf => one(i[0]),
            Cell::Inv => one(not(i[0])),
            Cell::Tri => match i[1] {
                L1 => (vec![(i[0], STRONG, g.t[0])], mem),
                L0 => (vec![(i[0], HIZ, g.t[0])], mem),
                _ => (vec![(LU, STRONG, g.t[0])], mem),
            },
            Cell::Oc => (vec![(i[0], if i[0] == L1 { HIZ } else { STRONG }, if i[0] == L1 { g.t[0] } else { g.t[1] })], mem),
            Cell::Oe => (vec![(i[0], if i[0] == L0 { HIZ } else { STRONG }, if i[0] == L0 { g.t[1] } else { g.t[0] })], mem),
            Cell::Pu => (vec![(L1, RESISTIVE, 0.0)], mem),
            Cell::Pd => (vec![(L0, RESISTIVE, 0.0)], mem),
            _ => {
                let n = i.len();
                let (kc, ks, kr) = (n - 3, n - 2, n - 1);
                let nt = g.t.len();
                let (tr, tf) = (g.t[nt - 2], g.t[nt - 1]);
                // dff family: clk set reset; latches: data en set reset
                let b = nt - 6;
                let (tclk, tset, trst) = (g.t[b], g.t[b + 1], g.t[b + 2]);
                let data = |m: u8| -> u8 {
                    match g.cell {
                        Cell::Dff | Cell::Dlat => i[0],
                        Cell::Tff => match i[0] {
                            L0 => m,
                            L1 => not(m),
                            _ => LU,
                        },
                        Cell::Jkff => match (i[0], i[1]) {
                            (L0, L0) => m,
                            (L1, L0) => L1,
                            (L0, L1) => L0,
                            (L1, L1) => not(m),
                            _ => LU,
                        },
                        _ => match (i[0], i[1]) {
                            (L0, L0) => m,
                            (L1, L0) => L1,
                            (L0, L1) => L0,
                            _ => LU,
                        },
                    }
                };
                let take = if g.cell.clocked() { !dc && i[kc] == L1 && was[kc] != L1 } else { i[kc] == L1 };
                let m = match (i[ks] == L1, i[kr] == L1) {
                    (true, true) => LU,
                    (true, false) => L1,
                    (false, true) => L0,
                    _ if take => data(mem),
                    _ => mem,
                };
                let d = if i[ks] != was[ks] {
                    tset
                } else if i[kr] != was[kr] {
                    trst
                } else if i[kc] != was[kc] || g.cell.clocked() {
                    tclk
                } else {
                    g.t[0]
                };
                (vec![(m, STRONG, d + dir(m, 0, tr, tf)), (not(m), STRONG, d + dir(not(m), 1, tr, tf))], m)
            }
        }
    }

    /// The settled network for the input values in `raw`, from the start state: gates in their order until nothing moves.
    /// A loop that never settles (a ring of inverters) keeps its last values and runs once time starts.
    fn settle(&mut self) {
        let (raw, edge) = (std::mem::take(&mut self.r.raw), std::mem::take(&mut self.r.edge));
        self.reset();
        (self.r.raw, self.r.edge) = (raw, edge);
        let na = self.dnode.len() - self.net.adc.len();
        for (k, v) in self.r.raw.iter().enumerate() {
            self.r.drv[na + k] = (*v, STRONG);
            self.r.want[na + k] = (*v, STRONG);
        }
        for n in 0..self.net.nodes {
            self.r.node[n] = self.resolve(n);
        }
        for _ in 0..self.net.gates.len() + 4 {
            let mut moved = false;
            for k in 0..self.net.gates.len() {
                let i = self.read(k);
                let (out, m) = self.eval(k, &i, &i, true);
                self.r.mem[k] = m;
                for (o, (v, s, _)) in out.into_iter().enumerate() {
                    let d = self.first[k] + o;
                    if self.r.drv[d] != (v, s) {
                        self.r.drv[d] = (v, s);
                        self.r.want[d] = (v, s);
                        if let Some(n) = self.dnode[d] {
                            let v = self.resolve(n);
                            moved |= v != self.r.node[n];
                            self.r.node[n] = v;
                        }
                    }
                }
                self.r.seen[k] = i;
            }
            if !moved {
                break;
            }
        }
    }

    fn post(&mut self, t: f64, d: usize, v: u8, s: u8) {
        if self.r.want[d] == (v, s) {
            return;
        }
        self.r.want[d] = (v, s);
        self.r.queue.retain(|e| e.1 != d || e.0 < t);
        self.r.queue.push((t, d, v, s));
    }

    fn touch(&mut self, k: usize, t: f64) {
        let i = self.read(k);
        let was = std::mem::take(&mut self.r.seen[k]);
        let (out, m) = self.eval(k, &i, &was, false);
        self.r.mem[k] = m;
        self.r.seen[k] = i;
        for (o, (v, s, d)) in out.into_iter().enumerate() {
            self.post(t + d, self.first[k] + o, v, s);
        }
    }

    /// Run every event up to `t`. True when an output bridge started to move.
    fn run(&mut self, t: f64) -> bool {
        let mut moved = false;
        let mut count = 0;
        loop {
            let te = self.r.queue.iter().map(|e| e.0).fold(f64::INFINITY, f64::min);
            if te > t + T_TOL {
                return moved;
            }
            // everything at this instant changes together, then each reader looks once
            let mut nodes: Vec<usize> = vec![];
            let mut k = 0;
            while k < self.r.queue.len() {
                if self.r.queue[k].0 <= te + 1e-15 {
                    let (_, d, v, s) = self.r.queue.swap_remove(k);
                    self.r.drv[d] = (v, s);
                    nodes.extend(self.dnode[d]);
                    count += 1;
                } else {
                    k += 1;
                }
            }
            nodes.sort_unstable();
            nodes.dedup();
            nodes.retain(|&n| {
                let v = self.resolve(n);
                let c = v != self.r.node[n];
                self.r.node[n] = v;
                c
            });
            let mut gates: Vec<usize> = nodes.iter().flat_map(|&n| self.readers[n].iter().copied()).collect();
            gates.sort_unstable();
            gates.dedup();
            for g in gates {
                self.touch(g, te);
            }
            for k in 0..self.net.dac.len() {
                if nodes.binary_search(&self.net.dac[k].node).is_ok() {
                    moved |= self.ramp(k, te.max(t));
                }
            }
            if count > MAX_EVENTS {
                self.looped = true;
                self.r.queue.clear();
                return moved;
            }
        }
    }

    fn level(&self, k: usize) -> f64 {
        let a = &self.net.dac[k];
        match self.r.node[a.node] {
            L0 => a.lo,
            L1 => a.hi,
            _ => a.un,
        }
    }

    fn ramp(&mut self, k: usize, t: f64) -> bool {
        let to = self.level(k);
        let a = &self.net.dac[k];
        let e = &mut self.r.edge[k];
        if to == e.target {
            return false;
        }
        let from = e.value(t);
        let full = if to > from { a.rise } else { a.fall };
        let swing = (a.hi - a.lo).abs();
        *e = Edge { from, target: to, t0: t, tr: (full * if swing > 0.0 { (to - from).abs() / swing } else { 1.0 }).max(1e-11) };
        true
    }

    fn value(&self, k: usize, x: &[f64]) -> u8 {
        let a = &self.net.adc[k];
        let v = x[self.nets[a.pin]];
        if a.lo > a.hi {
            // a Schmitt input (54LS14), which starts at 0 between its levels
            return if v >= a.lo || (v > a.hi && self.r.raw[k] == L1) { L1 } else { L0 };
        }
        if v <= a.lo {
            L0
        } else if v >= a.hi {
            L1
        } else {
            LU
        }
    }

    /// Time the input `k` crossed into its new value inside the last step.
    fn crossing(&self, k: usize, now: u8, a: &AcceptCtx) -> f64 {
        let b = &self.net.adc[k];
        let n = self.nets[b.pin];
        let Some(&p) = a.x_prev.get(n) else { return a.t };
        let q = a.x[n];
        let vth = match now {
            _ if b.lo > b.hi => if now == L1 { b.lo } else { b.hi },
            L0 => b.lo,
            L1 => b.hi,
            _ if q > p => b.lo,
            _ => b.hi,
        };
        if q == p {
            return a.t;
        }
        a.t_prev + (a.t - a.t_prev) * ((vth - p) / (q - p)).clamp(0.0, 1.0)
    }
}

/// The start value of a stored bit: 0, 1, or 2 for unknown.
fn ic(g: &Gate) -> u8 {
    match g.t[g.t.len() - 3] {
        v if v == 0.0 => L0,
        v if v == 1.0 => L1,
        _ => LU,
    }
}

/// Pins the network reads (they draw no current).
pub fn input_pins(p: &Part) -> Vec<usize> {
    p.str("net").and_then(|s| Net::parse(s, p.pins.len()).ok()).map_or(vec![], |n| {
        let outs: Vec<usize> = n.dac.iter().map(|d| d.pin).collect();
        let mut v: Vec<usize> = n.adc.iter().map(|a| a.pin).filter(|k| !outs.contains(k)).collect();
        v.sort_unstable();
        v.dedup();
        v
    })
}

/// Pins the network drives (sources to ground).
pub fn output_pins(p: &Part) -> Vec<usize> {
    p.str("net").and_then(|s| Net::parse(s, p.pins.len()).ok()).map_or(vec![], |n| {
        let mut v: Vec<usize> = n.dac.iter().map(|d| d.pin).collect();
        v.sort_unstable();
        v.dedup();
        v
    })
}

impl Device for DNet {
    fn setup(&mut self, s: &mut Setup) {
        for (k, a) in self.net.dac.iter().enumerate() {
            self.g[k] = G2::new(s, self.nets[a.pin], 0);
        }
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        for k in 0..self.g.len() {
            self.g[k].conductance(cx, 1.0 / ROUT);
            self.g[k].current(cx, -self.r.edge[k].value(cx.t) / ROUT);
        }
    }
    fn event(&self, a: &AcceptCtx) -> bool {
        (0..self.net.adc.len()).any(|k| self.value(k, a.x) != self.r.raw[k])
    }
    fn accept(&mut self, a: &AcceptCtx) -> bool {
        self.t = a.t;
        if a.dc {
            for k in 0..self.net.adc.len() {
                self.r.raw[k] = self.value(k, a.x);
            }
            self.settle();
            let mut changed = false;
            for k in 0..self.net.dac.len() {
                let v = self.level(k);
                changed |= v != self.r.edge[k].target;
                self.r.edge[k] = Edge::new(v, 1e-9);
            }
            return changed;
        }
        if !self.r.started {
            self.r.started = true;
            for k in 0..self.net.gates.len() {
                self.touch(k, a.t_prev);
            }
        }
        let na = self.dnode.len() - self.net.adc.len();
        for k in 0..self.net.adc.len() {
            let v = self.value(k, a.x);
            let old = self.r.raw[k];
            if v != old {
                let up = v == L1 || (v == LU && old == L0);
                let t = self.crossing(k, v, a) + if up { self.net.adc[k].rise } else { self.net.adc[k].fall };
                self.r.raw[k] = v;
                self.post(t, na + k, v, STRONG);
            }
        }
        let moved = self.run(a.t);
        if moved {
            a.smooth.set(true);
        }
        moved
    }
    fn has_breakpoints(&self) -> bool {
        true
    }
    fn next_breakpoint(&self, t: f64) -> f64 {
        let q = self.r.queue.iter().map(|e| e.0).filter(|&e| e > t).fold(f64::INFINITY, f64::min);
        self.r.edge.iter().map(|e| e.next_breakpoint(t)).fold(q, f64::min)
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        out.fill(0.0);
        for (k, a) in self.net.dac.iter().enumerate() {
            out[a.pin] += (x[self.nets[a.pin]] - self.r.edge[k].value(self.t)) / ROUT;
        }
    }
    fn update(&mut self, p: &Part) -> Result<bool, Diag> {
        Ok(p.str("net") == Some(self.src.as_str()))
    }
    fn digital(&self, out: &mut Vec<DigitalValue>) {
        for a in &self.net.dac {
            let v = self.r.node[a.node];
            out.push(DigitalValue { name: format!("p{}", a.pin + 1), width: 1, value: if v == LU { DigitalValue::UNKNOWN } else { v as u64 } });
        }
    }
    fn take_diags(&mut self) -> Vec<Diag> {
        if !self.looped || self.told {
            return vec![];
        }
        self.told = true;
        vec![Diag::error(codes::E_PARAM, format!("{} has a digital loop without delay.", self.id), "Give a gate in the loop a delay.").with_parts([self.id.clone()])]
    }
    fn save(&self) -> Vec<f64> {
        let r = &self.r;
        let mut v: Vec<f64> = r.raw.iter().chain(&r.mem).chain(&r.node).map(|&b| b as f64).collect();
        v.extend(r.drv.iter().map(|d| (d.0 + 4 * d.1) as f64));
        for e in &r.edge {
            e.save_into(&mut v);
        }
        v
    }
    fn restore(&mut self, s: &[f64]) {
        if s.len() != self.save().len() {
            return;
        }
        let r = &mut self.r;
        let mut k = 0;
        for b in r.raw.iter_mut().chain(r.mem.iter_mut()).chain(r.node.iter_mut()) {
            *b = s[k] as u8;
            k += 1;
        }
        for d in r.drv.iter_mut() {
            *d = (s[k] as u8 % 4, s[k] as u8 / 4);
            k += 1;
        }
        for e in r.edge.iter_mut() {
            *e = e.restored(s, k);
            k += 3;
        }
    }
    fn take_state(&mut self) -> Option<Box<dyn std::any::Any>> {
        Some(Box::new((self.src.clone(), std::mem::take(&mut self.r))))
    }
    fn give_state(&mut self, s: Box<dyn std::any::Any>) {
        if let Ok(b) = s.downcast::<(String, Run)>() {
            if b.0 == self.src {
                self.r = b.1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_that_does_not_read_is_refused_with_its_text() {
        for (s, want) in [
            ("and 0 1 2 1e-9 1e-9", "it has no >"),
            ("adc 9 0 1 2", "9 is not a pin"),
            ("foo 0 > 1", "foo is not an element"),
            ("tri 0 > 1", "tri has 1 inputs"),
            ("inv 0 > 1 -1e-9", "below 0"),
            ("inv 0 > 1", "no adc or dac"),
        ] {
            let e = Net::parse(s, 3).unwrap_err();
            assert!(e.contains(want), "{s}: {e}");
        }
    }

    fn settled(net: &str, npins: usize, pins: &[f64]) -> Vec<u8> {
        let mut d = DNet::build("U1".into(), net.into(), (1..=npins).collect(), Net::parse(net, npins).unwrap());
        let mut x = vec![0.0];
        x.extend(pins);
        for k in 0..d.net.adc.len() {
            d.r.raw[k] = d.value(k, &x);
        }
        d.settle();
        d.net.dac.iter().map(|a| d.r.node[a.node]).collect()
    }

    #[test]
    fn gates_follow_three_valued_logic() {
        let head = "adc 0 0 1 2;adc 1 1 1 2;";
        for (cell, want) in [
            ("and", [0, 0, 0, 1, 0, 2]),
            ("nand", [1, 1, 1, 0, 1, 2]),
            ("or", [0, 1, 1, 1, 2, 1]),
            ("nor", [1, 0, 0, 0, 2, 0]),
            ("xor", [0, 1, 1, 0, 2, 2]),
            ("xnor", [1, 0, 0, 1, 2, 2]),
        ] {
            let net = format!("{head}{cell} 0 1 > 2;dac 2 2 0 5 2.5");
            let got: Vec<u8> = [(0.0, 0.0), (0.0, 3.0), (3.0, 0.0), (3.0, 3.0), (0.0, 1.5), (3.0, 1.5)].iter().map(|&(a, b)| settled(&net, 3, &[a, b, 0.0])[0]).collect();
            assert_eq!(got, want, "{cell}");
        }
    }

    #[test]
    fn a_shared_node_takes_the_strongest_driver() {
        // two open collectors with a pull-up: a wired AND
        let net = "adc 0 0 1 2;adc 1 1 1 2;oc 0 > 2;oc 1 > 2;pu > 2;dac 2 2 0 5 2.5";
        let got: Vec<u8> = [(0.0, 0.0), (0.0, 3.0), (3.0, 0.0), (3.0, 3.0)].iter().map(|&(a, b)| settled(net, 3, &[a, b, 0.0])[0]).collect();
        assert_eq!(got, [0, 0, 0, 1]);
        // two tri-state buffers, one enabled at a time (node 2 inverted enables the second)
        let net = "adc 0 0 1 2;adc 1 1 1 2;tri 0 1 > 2;tri ~0 ~1 > 2;dac 2 2 0 5 2.5";
        let got: Vec<u8> = [(0.0, 0.0), (0.0, 3.0), (3.0, 0.0), (3.0, 3.0)].iter().map(|&(a, b)| settled(net, 3, &[a, b, 0.0])[0]).collect();
        assert_eq!(got, [1, 0, 0, 1]);
    }

    #[test]
    fn a_cross_coupled_pair_settles_and_a_ring_does_not_hang() {
        let net = "adc 0 0 1 2;adc 1 1 1 2;nand 0 3 > 2;nand 1 2 > 3;dac 2 2 0 5 2.5;dac 3 3 0 5 2.5";
        assert_eq!(settled(net, 4, &[0.0, 3.0, 0.0, 0.0]), [1, 0]);
        assert_eq!(settled(net, 4, &[3.0, 0.0, 0.0, 0.0]), [0, 1]);
        let q = settled(net, 4, &[3.0, 3.0, 0.0, 0.0]);
        assert_ne!(q[0], q[1]);
        settled("inv 0 > 1;inv 1 > 2;inv 2 > 0;dac 0 0 0 5 2.5", 1, &[0.0]);
    }
}
