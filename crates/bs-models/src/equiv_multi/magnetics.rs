//! Coupled inductors and transmission lines (`K`, `T`, `O`/`LTRA`) as the engine's own parts.
//!
//! A vendor subcircuit whose elements are R, C, L (with LTspice's `Rser` / `Rpar` / `Cpar`), coupled inductors
//! (`K`), lossless transmission lines (`T`) or lossy lines (`O` on an `LTRA` model) is turned into the engine's parts
//! element for element (`magnetics/flat.rs` reads the deck):
//!
//! * `R`, `C`, `L` -> `res`, `cap` (Rser as `esr`, Rpar as a parallel `res`), `ind` (Rser / Rpar / Cpar as `dcr` /
//!   `rp` / `cp`);
//! * a coupled set whose off-diagonal couplings are one core (`k_ij = c_i c_j`, leakage `(1 - c_i^2) L_i`) -> one
//!   `xfmr_wdg` on `core = al`: the largest winding first, turns `c_i sqrt(L_i / L_ref)`, `al = L_ref`, reversal by
//!   the sign of `c_i` and the rest of each winding as leakage;
//! * any other coupled set -> one `ind_matrix` with the full inductance matrix `L_ij = k_ij sqrt(L_i L_j)`; its
//!   positive definiteness is checked and stated (the engine runs the matrix the vendor wrote even when it is not
//!   positive definite, as ngspice does when its circuit is solvable);
//! * `T` -> `tline` (`z0`, `td`), `O`/`LTRA` -> `tline` on the same uniform lossy line (`z0 = sqrt(L/C)`,
//!   `td = len sqrt(L C)`, `r = R`, `g = G`, `len = LEN`, isolated reference conductors as in SPICE) with
//!   `ltra_dc = 1`: the DC equations of SPICE's `O` element, a series resistance `R len` from A+ to B+ and the
//!   return current carried from B- to A- (ngspice's LTRA return conductor is an ideal current source; the line's
//!   own 2-port DC limit differs on isolated / open reference pins, which is what the pin-pair bench drives);
//! * a node with no DC path to any pin (only capacitors: a tapped coil's tap capacitor) gets a 1 TOhm reference to
//!   ground, the resistance ngspice's `rshunt` gives it in the bench below.
//!
//! The record is a `multi` equivalent of the box's pins and the part's internal nodes (`{type: "multi", nodes,
//! units}`), so the live view builds the same engine parts.
//!
//! The check runs the live engine (`bs-engine`) on the record and the vendor model in ngspice on the same bench:
//! each pin pair is driven through 1 Ohm (the other pins on 1 GOhm, and again on ground), DC at +-5 V and the
//! small-signal pin current from 1 kHz to 100 MHz. A low bench resistance is needed for these parts: their windings
//! are milliohms to ohms and their leakage is microhenries, so a 1 kOhm source would hide both. The record is kept
//! within [`MAX_DC_ERR`] / [`MAX_AC_ERR`]; `err` and `max` are the worst measured DC and AC deviations.

mod flat;

use crate::fit_error::FitError;
use super::family::Family;
use super::{HowText, PinRig};
use crate::equiv::{EquivJob, EquivOut};
use crate::ng::NgFail;
use flat::{flatten, FlatErr, FlatNet, Mel, GND_NODE};
use serde_json::{json, Map, Value};
use std::collections::HashMap;

/// Worst relative DC pin-current deviation of the live engine from the vendor model (floor 1 nA + 1e-6 of the
/// largest current of the sweep): the limit kept for a record.
pub const MAX_DC_ERR: f64 = 0.01;
/// Worst relative deviation of the small-signal pin current (zero bias, 1 kHz to 100 MHz; floor 1e-3 of the largest
/// current of the sweep): the limit kept for a record.
pub const MAX_AC_ERR: f64 = 0.02;
/// Most pin pairs checked; larger parts are checked on pairs spread evenly over all of them.
const MAX_PAIRS: usize = 20;
/// Series resistance of the check bench (ohms). Low: a transformer's winding resistance and leakage are milliohms to
/// ohms and microhenries to henries; through 1 kOhm the winding resistance and the coupling would be hidden.
const BENCH_R: f64 = 1.0;
/// Largest drive of the DC sweep (V): +-5 V through 1 Ohm is at most 5 A in a winding, where the part's own
/// resistance (tenths of an ohm to kilohms) and the bench set the current.
const VMAX: f64 = 5.0;
/// DC sweep points (`-VMAX` to `+VMAX`): the translated parts are linear, a few points verify the scaling.
const DC_POINTS: usize = 5;
/// Small-signal sweep: 4 points per decade from 1 kHz to 100 MHz (21 points).
const AC_F1: f64 = 1e3;
const AC_F2: f64 = 100e6;
const AC_PPD: u32 = 4;
/// The open pins of the bench (the live engine's open pin; the same on both sides).
const SHUNT: f64 = 1e9;
/// Reference of a node that has no DC path to any pin (1 TOhm): what ngspice's `rshunt` adds in the bench.
const DC_REF: f64 = 1e12;
/// A coupling matrix is one core when every off-diagonal k is c_i c_j to this tolerance (the coefficients in the
/// decks are decimal constants; a set with unequal couplings is not one core even when the difference is small).
const RANK1_TOL: f64 = 1e-9;

// -------------------------------------------------------------------------------------------------------- model

/// One engine unit of the equivalent: its type, parameters and pin net indices (pins first, then the internal
/// nodes, then the circuit ground at `npins + nodes`, as `devices/subckt.rs` reads a `multi` record).
#[derive(Clone, Debug)]
pub struct Unit {
    pub ty: &'static str,
    pub p: Map<String, Value>,
    pub pins: Vec<usize>,
}

/// The translated magnetic network: units on the box's pins and internal nodes.
#[derive(Clone, Debug, Default)]
pub struct MagNet {
    pub npins: usize,
    pub nodes: usize,
    pub units: Vec<Unit>,
    /// coupled sets, of which `rank1` became `xfmr_wdg` and `matrices` an `ind_matrix` (`nonpd` of them not PD)
    pub k_sets: usize,
    pub rank1: usize,
    pub matrices: usize,
    pub nonpd: usize,
    pub n_res: usize,
    pub n_cap: usize,
    pub n_ind: usize,
    pub n_tline: usize,
    pub n_ltra: usize,
    /// internal nodes with no DC path to a pin: referenced to ground through [`DC_REF`]
    pub dc_refs: Vec<usize>,
}

/// One inductor of the flattened deck.
#[derive(Clone, Debug)]
struct Ind {
    name: String,
    a: String,
    b: String,
    l: f64,
    rser: f64,
    rpar: f64,
    cpar: f64,
}

/// A coupled set: its inductors (ordered, the largest first), `k_ij` between them, and whether one core represents
/// it (then `c` holds the winding coefficients).
struct Coupled {
    members: Vec<usize>,
    k: Vec<f64>,
    c: Option<Vec<f64>>,
    l: Vec<f64>,
    pd: bool,
}

fn spnum(x: f64) -> String {
    format!("{x:e}")
}

fn cholesky_ok(m: &[f64], n: usize) -> bool {
    bs_engine::devices::ind_matrix::matrix_is_positive_definite(m, n)
}

/// Node index assignment: pins are `0..npins`, internal nodes follow in order of appearance, the circuit ground is
/// `npins + nodes`.
struct Nodes {
    pins: Vec<String>,
    order: Vec<String>,
    map: HashMap<String, usize>,
    gnd_used: bool,
}

impl Nodes {
    fn new(pins: &[String]) -> Nodes {
        Nodes { pins: pins.to_vec(), order: vec![], map: HashMap::new(), gnd_used: false }
    }

    /// Index of a node name; `usize::MAX` for the ground until [`Nodes::finish`] fixes it.
    fn idx(&mut self, name: &str) -> Result<usize, FitError> {
        if name == GND_NODE {
            self.gnd_used = true;
            return Ok(usize::MAX);
        }
        if let Some(p) = name.strip_prefix("pin:") {
            let k = self.pins.iter().position(|x| x == p).ok_or_else(|| format!("the node `{name}` is not one of the subcircuit pins"))?;
            return Ok(k);
        }
        if let Some(&k) = self.map.get(name) {
            return Ok(k);
        }
        if name.starts_with("$g_") {
            // a PSpice global node inside a model: one node of this model
        }
        let k = self.pins.len() + self.order.len();
        self.order.push(name.to_string());
        self.map.insert(name.to_string(), k);
        Ok(k)
    }

    fn node(&self, name: &str, gnd: usize) -> Result<usize, FitError> {
        if name == GND_NODE {
            return Ok(gnd);
        }
        if let Some(p) = name.strip_prefix("pin:") {
            return self.pins.iter().position(|x| x == p).ok_or_else(|| format!("the node `{name}` is not one of the subcircuit pins").into());
        }
        self.map.get(name).copied().ok_or_else(|| format!("node `{name}` was not assigned").into())
    }

    fn nint(&self) -> usize {
        self.order.len()
    }

    /// The circuit ground of a `multi` record: always `npins + nodes`, whether or not the vendor model used it.
    fn gnd_index(&self) -> usize {
        self.pins.len() + self.order.len()
    }
}

fn mel_nodes(m: &Mel) -> Vec<&str> {
    match m {
        Mel::R { a, b, .. } | Mel::C { a, b, .. } | Mel::L { a, b, .. } => vec![a.as_str(), b.as_str()],
        Mel::K { .. } => vec![],
        Mel::T { a, b, c, d, .. } | Mel::O { a, b, c, d, .. } => vec![a.as_str(), b.as_str(), c.as_str(), d.as_str()],
    }
}

/// One core for every winding of the set? Solves `k_ij = c_i c_j` with members ordered so that the largest
/// inductance is winding 0: `c_0 = s > 0`, `c_i = k_0i / s`, `s^2 = k_0i k_0j / k_ij`. `None` when the couplings are
/// not of that form (unequal pairwise k, a chain with a zero k, a coupling outside -1..1).
fn rank1_coeffs(k: &[f64], m: usize) -> Option<Vec<f64>> {
    if m < 2 {
        return None;
    }
    if m == 2 {
        let k01 = k[1];
        if !(k01.abs() > 0.0) || !k01.is_finite() || k01.abs() > 1.0 + 1e-12 {
            return None;
        }
        let s = k01.abs();
        return Some(vec![s, k01 / s]);
    }
    // s^2 from the first pair among windings 1.. with a non-zero coupling
    let mut s2: Option<f64> = None;
    'find: for i in 1..m {
        for j in i + 1..m {
            let kij = k[i * m + j];
            if kij.abs() > 1e-15 {
                let k0i = k[i];
                let k0j = k[j];
                if k0i.abs() <= 1e-15 || k0j.abs() <= 1e-15 {
                    return None;
                }
                s2 = Some(k0i * k0j / kij);
                break 'find;
            }
        }
    }
    let s2 = s2?;
    if !(s2 > 0.0) || s2 > 1.0 + 1e-9 {
        return None;
    }
    let s = s2.sqrt();
    let mut c = vec![0.0; m];
    c[0] = s;
    for i in 1..m {
        let ci = k[i] / s;
        if ci.abs() > 1.0 + 1e-6 {
            return None;
        }
        c[i] = ci;
    }
    for i in 0..m {
        for j in i + 1..m {
            if (k[i * m + j] - c[i] * c[j]).abs() > RANK1_TOL {
                return None;
            }
        }
    }
    Some(c)
}

/// Translate a flattened model into engine units.
pub fn build(flat: &FlatNet) -> Result<MagNet, FitError> {
    // inductors, by name
    let mut inds: Vec<Ind> = vec![];
    let mut ind_by_name: HashMap<String, usize> = HashMap::new();
    for m in &flat.elements {
        if let Mel::L { name, a, b, l, rser, rpar, cpar } = m {
            ind_by_name.insert(name.clone(), inds.len());
            inds.push(Ind { name: name.clone(), a: a.clone(), b: b.clone(), l: *l, rser: *rser, rpar: *rpar, cpar: *cpar });
        }
    }
    // couplings between inductors that carry inductance; a zero-valued inductor is a short and decouples
    let mut kmap: HashMap<(usize, usize), f64> = HashMap::new();
    for m in &flat.elements {
        let Mel::K { refs, k, .. } = m else { continue };
        let mut rr: Vec<usize> = vec![];
        for r in refs {
            let Some(&i) = ind_by_name.get(r) else {
                return Err(format!("the coupling card names `{r}`, which is not an inductor of the model").into());
            };
            if !(inds[i].l > 0.0) || rr.contains(&i) {
                continue;
            }
            rr.push(i);
        }
        if !(kind_ok(*k)) || rr.len() < 2 {
            continue;
        }
        for x in 0..rr.len() {
            for y in x + 1..rr.len() {
                let (i, j) = if rr[x] < rr[y] { (rr[x], rr[y]) } else { (rr[y], rr[x]) };
                match kmap.get(&(i, j)) {
                    Some(&old) if (old - *k).abs() > 1e-9 => {
                        return Err(format!("two coupling cards couple `{}` and `{}` with different coefficients ({old} and {k})", inds[i].name, inds[j].name).into());
                    }
                    _ => {
                        kmap.insert((i, j), *k);
                    }
                }
            }
        }
    }
    // connected sets of coupled inductors (union-find over the couplings)
    let n = inds.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn root(parent: &mut Vec<usize>, mut x: usize) -> usize {
        while parent[x] != x {
            parent[x] = parent[parent[x]];
            x = parent[x];
        }
        x
    }
    let keys: Vec<(usize, usize)> = {
        let mut k: Vec<(usize, usize)> = kmap.keys().copied().collect();
        k.sort();
        k
    };
    for &(i, j) in &keys {
        let (a, b) = (root(&mut parent, i), root(&mut parent, j));
        if a != b {
            parent[a] = b;
        }
    }
    let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
    for &(i, j) in &keys {
        for x in [i, j] {
            let r = root(&mut parent, x);
            let g = groups.entry(r).or_default();
            if !g.contains(&x) {
                g.push(x);
            }
        }
    }
    let mut set_list: Vec<Vec<usize>> = groups.into_values().collect();
    for g in &mut set_list {
        // largest self inductance first: it is winding 0 (the reference of `xfmr_wdg`)
        g.sort();
        let (mut best, mut bl) = (0usize, f64::NEG_INFINITY);
        for (pos, &i) in g.iter().enumerate() {
            if inds[i].l > bl {
                bl = inds[i].l;
                best = pos;
            }
        }
        g.rotate_left(best);
    }
    set_list.sort_by_key(|g| g[0]);
    let mut coupled: Vec<Coupled> = vec![];
    for g in &set_list {
        let m = g.len();
        let mut k = vec![0.0; m * m];
        for i in 0..m {
            k[i * m + i] = 1.0;
            for j in i + 1..m {
                let (a, b) = if g[i] < g[j] { (g[i], g[j]) } else { (g[j], g[i]) };
                let val = kmap.get(&(a, b)).copied().unwrap_or(0.0);
                k[i * m + j] = val;
                k[j * m + i] = val;
            }
        }
        let mut l = vec![0.0; m * m];
        for i in 0..m {
            l[i * m + i] = inds[g[i]].l;
            for j in i + 1..m {
                let v = k[i * m + j] * (inds[g[i]].l * inds[g[j]].l).sqrt();
                l[i * m + j] = v;
                l[j * m + i] = v;
            }
        }
        let pd = cholesky_ok(&l, m);
        let c = rank1_coeffs(&k, m);
        coupled.push(Coupled { members: g.clone(), k, c, l, pd });
    }
    let mut comp_of: HashMap<usize, usize> = HashMap::new();
    for (ci, c) in coupled.iter().enumerate() {
        for &i in &c.members {
            comp_of.insert(i, ci);
        }
    }

    // node assignment: every element's nodes first, then a series node per winding of a matrix set that carries Rser
    let mut nodes = Nodes::new(&flat.pins);
    for m in &flat.elements {
        for name in mel_nodes(m) {
            nodes.idx(name)?;
        }
    }
    let mut mid: HashMap<(usize, usize), String> = HashMap::new();
    for (ci, c) in coupled.iter().enumerate() {
        if c.c.is_some() {
            continue;
        }
        for (pos, &i) in c.members.iter().enumerate() {
            if inds[i].rser > 0.0 && inds[i].rser.is_finite() {
                let name = format!("@series:{ci}:{pos}");
                nodes.idx(&name)?;
                mid.insert((ci, pos), name);
            }
        }
    }
    let nint = nodes.nint();
    let gnd = nodes.gnd_index();
    let mut net = MagNet { npins: flat.pins.len(), nodes: nint, k_sets: coupled.len(), ..Default::default() };

    // ---- elements
    let mut emit_res = |net: &mut MagNet, a: usize, b: usize, r: f64| {
        net.units.push(Unit { ty: "res", p: Map::from_iter([("r".to_string(), json!(r))]), pins: vec![a, b] });
        net.n_res += 1;
    };
    let mut emit_cap = |net: &mut MagNet, a: usize, b: usize, c: f64, esr: f64| {
        let mut p = Map::new();
        p.insert("c".to_string(), json!(c));
        if esr > 0.0 {
            p.insert("esr".to_string(), json!(esr));
        }
        net.units.push(Unit { ty: "cap", p, pins: vec![a, b] });
        net.n_cap += 1;
    };
    // an inductor on its own: `ind` with dcr / rp / cp; a zero-valued one is a short (ngspice reads L = 0 as a 0 V short)
    let emit_free_ind = |net: &mut MagNet, nodes: &Nodes, gnd: usize, ind: &Ind| -> Result<(), FitError> {
        let (a, b) = (nodes.node(&ind.a, gnd)?, nodes.node(&ind.b, gnd)?);
        if !(ind.l > 0.0) {
            net.units.push(Unit { ty: "vdc", p: Map::from_iter([("v".to_string(), json!(0.0))]), pins: vec![a, b] });
            net.n_ind += 1;
            return Ok(());
        }
        let mut p = Map::new();
        p.insert("l".to_string(), json!(ind.l));
        if ind.rser > 0.0 {
            p.insert("dcr".to_string(), json!(ind.rser));
        }
        if ind.cpar > 0.0 {
            p.insert("cp".to_string(), json!(ind.cpar));
        }
        if ind.rpar > 0.0 {
            p.insert("rp".to_string(), json!(ind.rpar));
        }
        net.units.push(Unit { ty: "ind", p, pins: vec![a, b] });
        net.n_ind += 1;
        Ok(())
    };

    let mut emitted: Vec<bool> = vec![false; coupled.len()];
    for m in &flat.elements {
        match m {
            Mel::R { a, b, r } => {
                let (ia, ib) = (nodes.node(a, gnd)?, nodes.node(b, gnd)?);
                if *r > 0.0 {
                    emit_res(&mut net, ia, ib, *r);
                } else {
                    // a 0 Ohm resistor is a short
                    net.units.push(Unit { ty: "vdc", p: Map::from_iter([("v".to_string(), json!(0.0))]), pins: vec![ia, ib] });
                }
            }
            Mel::C { a, b, c, rser, rpar } => {
                let (ia, ib) = (nodes.node(a, gnd)?, nodes.node(b, gnd)?);
                emit_cap(&mut net, ia, ib, *c, *rser);
                if *rpar > 0.0 {
                    emit_res(&mut net, ia, ib, *rpar);
                }
            }
            Mel::L { name, .. } => {
                let Some(&i) = ind_by_name.get(name) else { return Err(format!("inductor `{name}` was lost").into()) };
                let Some(&ci) = comp_of.get(&i) else {
                    emit_free_ind(&mut net, &nodes, gnd, &inds[i])?;
                    continue;
                };
                if emitted[ci] {
                    continue;
                }
                emitted[ci] = true;
                let c = &coupled[ci];
                // parallel Rpar / Cpar of the windings that carry one: across the winding terminals
                let terminals: Vec<(usize, usize)> = c
                    .members
                    .iter()
                    .map(|&k| Ok((nodes.node(&inds[k].a, gnd)?, nodes.node(&inds[k].b, gnd)?)))
                    .collect::<Result<_, FitError>>()?;
                for (pos, &k) in c.members.iter().enumerate() {
                    let (ta, tb) = terminals[pos];
                    if inds[k].rpar > 0.0 {
                        emit_res(&mut net, ta, tb, inds[k].rpar);
                    }
                    if inds[k].cpar > 0.0 {
                        emit_cap(&mut net, ta, tb, inds[k].cpar, 0.0);
                    }
                }
                if let Some(coef) = &c.c {
                    let m = c.members.len();
                    let lref = inds[c.members[0]].l;
                    let mut windings: Vec<Value> = vec![];
                    let mut pins: Vec<usize> = vec![];
                    for pos in 0..m {
                        let k = c.members[pos];
                        let v = coef[pos] * (inds[k].l / lref).sqrt();
                        let n = v.abs();
                        if !(n > 0.0) || !n.is_finite() {
                            return Err(format!("winding `{}` of a one-core set comes out with {n} turns", inds[k].name).into());
                        }
                        let llk = (1.0 - coef[pos] * coef[pos]).max(0.0) * inds[k].l;
                        let mut w = Map::new();
                        w.insert("name".into(), json!(format!("W{pos}")));
                        w.insert("pins".into(), json!([format!("W{pos}a"), format!("W{pos}b")]));
                        w.insert("turns".into(), json!([n]));
                        w.insert("rev".into(), json!([v < 0.0]));
                        if inds[k].rser > 0.0 {
                            w.insert("r".into(), json!(inds[k].rser));
                        }
                        w.insert("llk".into(), json!(llk));
                        windings.push(Value::Object(w));
                        pins.push(terminals[pos].0);
                        pins.push(terminals[pos].1);
                    }
                    let mut p = Map::new();
                    p.insert("windings".into(), json!(windings));
                    p.insert("core".into(), json!("al"));
                    p.insert("al".into(), json!(lref));
                    p.insert("k".into(), json!(1.0));
                    net.units.push(Unit { ty: "xfmr_wdg", p, pins });
                    net.rank1 += 1;
                } else {
                    let m = c.members.len();
                    let mut rows: Vec<Value> = vec![];
                    for row in 0..m {
                        let r: Vec<Value> = (0..m).map(|col| json!(c.l[row * m + col])).collect();
                        rows.push(Value::Array(r));
                    }
                    let mut pins: Vec<usize> = vec![];
                    for pos in 0..m {
                        let k = c.members[pos];
                        let (ta, tb) = terminals[pos];
                        let a = match mid.get(&(ci, pos)) {
                            Some(name) => {
                                let ia = nodes.node(name, gnd)?;
                                emit_res(&mut net, ta, ia, inds[k].rser);
                                ia
                            }
                            None => ta,
                        };
                        pins.push(a);
                        pins.push(tb);
                    }
                    let mut p = Map::new();
                    p.insert("l".into(), json!(rows));
                    p.insert("n".into(), json!(m));
                    net.units.push(Unit { ty: "ind_matrix", p, pins });
                    net.matrices += 1;
                    if !c.pd {
                        net.nonpd += 1;
                    }
                }
            }
            Mel::K { .. } => {}
            Mel::T { a, b, c: c2, d, z0, td } => {
                let (ia, ib, ic, id) = (nodes.node(a, gnd)?, nodes.node(b, gnd)?, nodes.node(c2, gnd)?, nodes.node(d, gnd)?);
                let mut p = Map::new();
                p.insert("z0".into(), json!(z0));
                p.insert("td".into(), json!(td));
                // A lossless line of the engine is an exact short at DC. A model that ties a line's two ports
                // together through series inductances (an RF transformer) then has a zero-resistance loop whose DC
                // current is undetermined; ngspice's own `T` has a micro-ohm there, which resolves it. The same
                // 1 uOhm series resistance (r per metre, len = 1) keeps the loop well posed and is 1e-8 of Z0.
                p.insert("r".into(), json!(1e-6));
                p.insert("len".into(), json!(1.0));
                p.insert("rref".into(), json!(0.0));
                net.units.push(Unit { ty: "tline", p, pins: vec![ia, ib, ic, id] });
                net.n_tline += 1;
            }
            Mel::O { a, b, c: c2, d, r, l, c_per, g, len } => {
                let (ia, ib, ic, id) = (nodes.node(a, gnd)?, nodes.node(b, gnd)?, nodes.node(c2, gnd)?, nodes.node(d, gnd)?);
                if !(*l > 0.0 && *c_per > 0.0 && *len > 0.0) {
                    return Err(format!("a lossy line with L = {l}, C = {c_per}, LEN = {len}").into());
                }
                let z0 = (*l / *c_per).sqrt();
                let td = *len * (*l * *c_per).sqrt();
                let mut p = Map::new();
                p.insert("z0".into(), json!(z0));
                p.insert("td".into(), json!(td));
                p.insert("r".into(), json!(r));
                p.insert("g".into(), json!(g));
                p.insert("len".into(), json!(len));
                p.insert("rref".into(), json!(0.0));
                // ngspice's O/LTRA DC: R len between A+ and B+, the return current carried from B- to A- (the
                // line's own 2-port DC limit is not the same on open / isolated reference pins; the vendor
                // bench drives every pin pair, open and grounded). `ltra_dc` is the constant-R O DC model; a
                // line with a shunt G keeps the lossy 2-port DC limit.
                if *g == 0.0 {
                    p.insert("ltra_dc".into(), json!(1.0));
                }
                net.units.push(Unit { ty: "tline", p, pins: vec![ia, ib, ic, id] });
                net.n_ltra += 1;
            }
        }
    }

    // ---- DC references of nodes reachable from no pin and no ground (only capacitors: a floating internal node)
    let total = flat.pins.len() + nint + 1;
    let gidx = gnd;
    let mut parent_dc: Vec<usize> = (0..total).collect();
    fn root_dc(p: &mut Vec<usize>, mut x: usize) -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }
        x
    }
    let join = |p: &mut Vec<usize>, a: usize, b: usize| {
        if a < total && b < total {
            let (ra, rb) = (root_dc(p, a), root_dc(p, b));
            if ra != rb {
                p[ra] = rb;
            }
        }
    };
    for u in &net.units {
        match u.ty {
            "res" | "ind" | "vdc" => {
                if u.pins.len() >= 2 {
                    join(&mut parent_dc, u.pins[0], u.pins[1]);
                }
            }
            "xfmr_wdg" => {
                // winding k is pins 2k and 2k+1; the core joins no two windings at DC
                let m = u.pins.len() / 2;
                for k in 0..m {
                    join(&mut parent_dc, u.pins[2 * k], u.pins[2 * k + 1]);
                }
            }
            "ind_matrix" => {
                let m = u.pins.len() / 2;
                for k in 0..m {
                    join(&mut parent_dc, u.pins[2 * k], u.pins[2 * k + 1]);
                }
            }
            "tline" => {
                // a transmission line conducts from port 1 to port 2 at DC (v1 = v2 + loop resistance)
                if u.pins.len() == 4 {
                    join(&mut parent_dc, u.pins[0], u.pins[2]);
                    join(&mut parent_dc, u.pins[1], u.pins[3]);
                }
            }
            _ => {}
        }
    }
    // components that contain no pin and no ground are floating at DC
    let mut has_pin: HashMap<usize, bool> = HashMap::new();
    for k in 0..total {
        let r = root_dc(&mut parent_dc, k);
        let e = has_pin.entry(r).or_insert(false);
        if k < flat.pins.len() || k == gidx {
            *e = true;
        }
    }
    let mut refs: Vec<usize> = vec![];
    for k in flat.pins.len()..total {
        if k == gidx {
            continue;
        }
        let r = root_dc(&mut parent_dc, k);
        if !*has_pin.get(&r).unwrap_or(&false) && !refs.contains(&k) {
            refs.push(k);
        }
    }
    if !refs.is_empty() {
        for &k in &refs {
            emit_res(&mut net, k, gnd, DC_REF);
        }
    }
    net.dc_refs = refs;
    Ok(net)
}

fn kind_ok(k: f64) -> bool {
    k.is_finite() && k.abs() <= 1.0 + 1e-9
}

/// The record: `{type: "multi", nodes, units: [{type, p, pins}]}`.
pub fn equiv_value(net: &MagNet) -> Value {
    let units: Vec<Value> = net.units.iter().map(|u| json!({ "type": u.ty, "p": u.p, "pins": u.pins })).collect();
    let mut e = json!({ "type": "multi", "p": {}, "units": units });
    if net.nodes > 0 {
        e["nodes"] = json!(net.nodes);
    }
    e
}

// ---------------------------------------------------------------------------------------------------- structure

/// Which pins are joined by the network (any unit, including a capacitive or magnetic coupling at AC) and the pairs
/// the bench drives: every pair of pins within one component, spread evenly up to `cap`.
fn pairs(net: &MagNet, cap: usize) -> (Vec<(usize, usize)>, usize) {
    let total = net.npins + net.nodes + 1;
    let mut comp: Vec<usize> = (0..total).collect();
    fn root(c: &mut Vec<usize>, mut x: usize) -> usize {
        while c[x] != x {
            c[x] = c[c[x]];
            x = c[x];
        }
        x
    }
    let mut join = |c: &mut Vec<usize>, a: usize, b: usize| {
        if a < total && b < total {
            let (ra, rb) = (root(c, a), root(c, b));
            if ra != rb {
                c[ra] = rb;
            }
        }
    };
    for u in &net.units {
        match u.ty {
            "xfmr_wdg" | "ind_matrix" => {
                // every winding of the set is magnetically coupled to the others: one component of its pins
                for w in u.pins.windows(2) {
                    join(&mut comp, w[0], w[1]);
                }
            }
            _ => {
                for w in u.pins.windows(2) {
                    join(&mut comp, w[0], w[1]);
                }
            }
        }
    }
    let mut out = vec![];
    for a in 0..net.npins {
        for b in a + 1..net.npins {
            if root(&mut comp, a) == root(&mut comp, b) {
                out.push((a, b));
            }
        }
    }
    let all = out.len();
    if all > cap {
        out = (0..cap).map(|i| out[(i * all) / cap]).collect();
    }
    (out, all)
}

fn pct(x: f64) -> String {
    if x < 1e-4 {
        "0.01 %".to_string()
    } else {
        format!("{:.2} %", x * 100.0)
    }
}

/// The one-line description of the record for `how`.
fn describe(net: &MagNet, names: &[String]) -> String {
    let mut parts: Vec<String> = vec![];
    if net.rank1 > 0 {
        parts.push(format!("{} coupled-inductor set{} on one core each (`xfmr_wdg`)", net.rank1, if net.rank1 == 1 { "" } else { "s" }));
    }
    if net.matrices > 0 {
        parts.push(format!(
            "{} full inductance matrix{} (`ind_matrix`; {})",
            net.matrices,
            if net.matrices == 1 { "" } else { "es" },
            if net.nonpd == 0 {
                "positive definite".to_string()
            } else if net.nonpd == net.matrices {
                "not positive definite: the vendor couplings themselves, as written".to_string()
            } else {
                format!("{} not positive definite", net.nonpd)
            }
        ));
    }
    if net.n_tline > 0 {
        parts.push(format!("{} lossless transmission line{} (`T`)", net.n_tline, if net.n_tline == 1 { "" } else { "s" }));
    }
    if net.n_ltra > 0 {
        parts.push(format!("{} lossy line{} (`O` on an `LTRA` model)", net.n_ltra, if net.n_ltra == 1 { "" } else { "s" }));
    }
    let mut passive: Vec<String> = vec![];
    for (k, n) in [("res", net.n_res), ("cap", net.n_cap), ("ind", net.n_ind)] {
        if n > 0 {
            passive.push(format!("{n} {k}"));
        }
    }
    if !passive.is_empty() {
        parts.push(passive.join(", "));
    }
    let pin = |k: usize| names.get(k).cloned().unwrap_or_else(|| (k + 1).to_string());
    let mut s = format!("a magnetic network: {}", parts.join("; "));
    if let Some((a, b)) = net.units.iter().find_map(|u| (u.ty == "xfmr_wdg" || u.ty == "ind_matrix").then(|| (u.pins[0], u.pins[3]))).filter(|_| net.k_sets == 1) {
        if net.rank1 == 1 {
            let w = net.units.iter().find(|u| u.ty == "xfmr_wdg").map(|u| u.pins.len() / 2).unwrap_or(0);
            s = format!("a {} winding transformer on its pins {} / {}: {}", w, pin(a), pin(b), parts.join("; "));
        }
    }
    s
}

// -------------------------------------------------------------------------------------------------------- bench

/// The engine-side workbench around the record (`{type: "multi", ...}`): V1 drives pin `a` through `BENCH_R`, pin
/// `b` is grounded, the other pins are either open on 1 GOhm (`short == false`) or grounded (`short == true`).
fn bench_circuit(equiv: &Value, npins: usize, a: usize, b: usize, short: bool) -> Result<bs_engine::Circuit, FitError> {
    let pinout: Vec<String> = (0..npins).map(|k| format!("P{k}:l")).collect();
    let mut parts: Vec<Value> = vec![];
    let mut labels: Vec<Value> = vec![];
    let mut x: i32 = 0;
    let mut place = |id: &str, ty: &str, nets: &[String], p: Value, parts: &mut Vec<Value>, labels: &mut Vec<Value>| {
        let mut pins: Vec<Value> = vec![];
        for n in nets {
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
    place("V1", "vdc", &["IN".into(), "0".into()], json!({"v": 0.0, "ac_mag": 1.0}), &mut parts, &mut labels);
    place("R1", "res", &["IN".into(), "PA".into()], json!({"r": BENCH_R}), &mut parts, &mut labels);
    let pin_net = |k: usize| {
        if k == a {
            "PA".to_string()
        } else if k == b || short {
            "0".to_string()
        } else {
            format!("Q{k}")
        }
    };
    let nets: Vec<String> = (0..npins).map(pin_net).collect();
    place("U", "subckt", &nets, json!({"pinout": pinout.join(" "), "model": "EQUIV", "equiv": equiv}), &mut parts, &mut labels);
    if !short {
        for k in (0..npins).filter(|&k| k != a && k != b) {
            place(&format!("RL{k}"), "res", &[format!("Q{k}"), "0".into()], json!({"r": SHUNT}), &mut parts, &mut labels);
        }
    }
    let doc = json!({"bsc": 1, "name": "magnetics bench", "parts": parts, "wires": [], "labels": labels});
    bs_engine::load(&doc.to_string()).map_err(|d| format!("the live engine refuses the record: {}", d.first().map(|d| d.message.clone()).unwrap_or_default()).into())
}

fn eng_err(d: Vec<bs_engine::Diag>) -> String {
    d.first().map(|d| d.message.chars().take(160).collect::<String>()).unwrap_or_default()
}

/// Result of the check: worst DC and AC deviations of the live engine from the vendor model.
#[derive(Clone, Debug, Default)]
pub struct Checked {
    pub dc: f64,
    pub ac: f64,
    /// the AC deviation with the floor of the strictest reading (1e-6 of the largest current): a diagnostic; the
    /// limit is kept on `ac` (the network family's floor)
    pub ac_strict: f64,
    pub pairs: usize,
    pub all_pairs: usize,
    pub vmax: f64,
    pub bench_r: f64,
    pub worst_dc: String,
    pub worst_ac: String,
    pub rshunt: bool,
    /// pair/configurations the vendor model itself could not be solved in (an ideal line's zero-resistance loop with
    /// the other pins grounded): skipped, not compared
    pub skipped: usize,
}

/// Why a check could not finish: an ngspice failure (fatal or not) or an engine/record error.
enum CheckFail {
    Ng(NgFail),
    Msg(String),
}

impl From<NgFail> for CheckFail {
    fn from(f: NgFail) -> CheckFail {
        CheckFail::Ng(f)
    }
}

/// The vendor bench around `XDUT`: V1 drives `p{a}` through `BENCH_R` (pin `b` on ground in `rig.nodes`), the
/// other pins open on 1 GOhm (or grounded when `short`).
fn vendor_src(npins: usize, a: usize, b: usize, short: bool, rshunt: bool) -> Vec<String> {
    let mut s: Vec<String> = vec![];
    if rshunt {
        s.push(".options rshunt=1e12".into());
    }
    s.push("v1 s 0 dc 0 ac 1".into());
    s.push("vmp s sp 0".into());
    s.push(format!("rbp sp p{a} {}", spnum(BENCH_R)));
    for k in (0..npins).filter(|&k| k != a && k != b) {
        if short {
            s.push(format!("vsh{k} p{k} 0 0"));
        } else {
            s.push(format!("rlp{k} p{k} 0 {}", spnum(SHUNT)));
        }
    }
    s
}

fn cx_mag(c: &(f64, f64)) -> f64 {
    (c.0 * c.0 + c.1 * c.1).sqrt()
}

/// Run the vendor model and the live engine on the same bench and compare the pin currents. A pair/config in which
/// ngspice itself cannot solve the vendor model (a zero-resistance DC loop of an ideal line with the other pins
/// grounded) is skipped and counted; the others are compared.
fn check(rig: &mut PinRig, net: &MagNet, _names: &[String], equiv: &Value) -> Result<Checked, CheckFail> {
    let npins = net.npins;
    let rshunt = !net.dc_refs.is_empty();
    let (prs, all) = pairs(net, MAX_PAIRS);
    let total_cfg = prs.len() * 2;
    let mut out = Checked { pairs: prs.len(), all_pairs: all, vmax: VMAX, bench_r: BENCH_R, rshunt, ..Default::default() };
    if prs.is_empty() {
        return Ok(out);
    }
    let mut last_skip = String::new();
    for &(a, b) in &prs {
        for short in [false, true] {
            match check_config(rig, net, equiv, a, b, short, &mut out) {
                Ok(()) => {}
                Err(CheckFail::Ng(e)) => {
                    if e.fatal || rig.dead {
                        return Err(CheckFail::Ng(e));
                    }
                    if std::env::var_os("BSPICE_EQUIV_DEBUG").is_some() {
                        eprintln!("  skip pair {}-{} short={short}: {}", a + 1, b + 1, e.message.chars().take(120).collect::<String>());
                    }
                    out.skipped += 1;
                    last_skip = format!("pins {}-{}: {}", a + 1, b + 1, e.message.chars().take(120).collect::<String>());
                }
                Err(e) => return Err(e),
            }
        }
    }
    if out.skipped == total_cfg {
        let msg = format!("the vendor model could not be solved in any bench configuration: {last_skip}");
        if rig.mode == crate::ng::Mode::Ltpsa {
            // the raw text may not run where the converted text does: let the driver try the converted text
            return Err(CheckFail::Ng(NgFail { kind: "run".into(), message: format!("magnetics: {msg}"), deck_line: None, lines: vec![], fatal: false }));
        }
        return Err(CheckFail::Msg(msg));
    }
    rig.nodes = vec!["0".into(); npins];
    Ok(out)
}

/// One pin pair in one termination (the other pins open on 1 GOhm, or grounded): vendor ngspice and the live engine
/// on the same bench, DC at +-5 V and AC from 1 kHz to 100 MHz.
#[allow(clippy::too_many_arguments)]
fn check_config(rig: &mut PinRig, net: &MagNet, equiv: &Value, a: usize, b: usize, short: bool, out: &mut Checked) -> Result<(), CheckFail> {
    let npins = net.npins;
    let rshunt = !net.dc_refs.is_empty();
    let step = 2.0 * VMAX / (DC_POINTS as f64 - 1.0);
    // ---------------- vendor: ngspice on the vendor model
    let src = vendor_src(npins, a, b, short, rshunt);
    rig.nodes = (0..npins).map(|k| if k == b { "0".to_string() } else { format!("p{k}") }).collect();
    let title = if short { "magnetics dc short" } else { "magnetics dc" };
    let p = rig.run(title, &src, &format!(".dc v1 {} {} {}", spnum(-VMAX), spnum(VMAX), spnum(step)))?;
    let Some(xv) = p.get("i(vmp)") else { return Err(CheckFail::Msg("no i(vmp) in the vendor DC sweep".into())) };
    let xv = xv.clone();
    let xmax = xv.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
    // ---------------- engine: bs-engine on the record
    let c = bench_circuit(equiv, npins, a, b, short).map_err(|e| CheckFail::Msg(e.into()))?;
    let w = bs_engine::analysis::dc_sweep(&c, "V1", -VMAX, VMAX, step).map_err(|d| CheckFail::Msg(format!("the live engine's DC sweep: {}", eng_err(d))))?;
    let Some(yv) = w.get("I(R1)") else { return Err(CheckFail::Msg("no I(R1) in the live engine's DC sweep".into())) };
    if yv.values.len() != xv.len() {
        return Err(CheckFail::Msg(format!("DC sweep lengths differ: vendor {} points, engine {}", xv.len(), yv.values.len())));
    }
    if std::env::var_os("BSPICE_EQUIV_DEBUG").is_some() {
        eprintln!("  dc pair {}-{} short={short}: vendor {:?} engine {:?}", a + 1, b + 1, xv, yv.values);
    }
    for (k, (x, y)) in xv.iter().zip(&yv.values).enumerate() {
        // 100 nA floor: the open-pin shunt current at the bench voltage is 5 V / 1 GOhm = 5 nA, and at 1 Ohm the live
        // engine's operating-point voltage tolerance (~1e-9 V) is a few nA of current: a pair whose DC current is
        // below the floor carries no DC information (a 10 mOhm winding still carries 5 A, a 10 kOhm path 0.5 mA)
        let e = (y - x).abs() / (x.abs() + 1e-7 + 1e-6 * xmax);
        if e > out.dc {
            out.dc = e;
            out.worst_dc = format!("pins {}-{} at {:.2} V{}", a + 1, b + 1, w.t.get(k).copied().unwrap_or(0.0), if short { " (other pins grounded)" } else { "" });
        }
    }
    // ---------------- AC: zero bias, 1 kHz to 100 MHz
    let ac = rig.run(if short { "magnetics ac short" } else { "magnetics ac" }, &src, &format!(".ac dec {} {} {}", AC_PPD, spnum(AC_F1), spnum(AC_F2)))?;
    let Some(xc) = ac.cget("i(vmp)") else { return Err(CheckFail::Msg("no i(vmp) in the vendor AC sweep".into())) };
    let xc = xc.clone();
    let xmaxc = xc.iter().map(cx_mag).fold(0.0_f64, f64::max);
    let c = bench_circuit(equiv, npins, a, b, short).map_err(|e| CheckFail::Msg(e.into()))?;
    let acr = bs_engine::analysis::ac(&c, "V1", AC_F1, AC_F2, AC_PPD).map_err(|d| CheckFail::Msg(format!("the live engine's AC sweep: {}", eng_err(d))))?;
    let Some(vpa) = acr.get("V(PA)") else { return Err(CheckFail::Msg("no V(PA) in the live engine's AC sweep".into())) };
    if vpa.mag_db.len() != xc.len() {
        return Err(CheckFail::Msg(format!("AC sweep lengths differ: vendor {} points, engine {}", xc.len(), vpa.mag_db.len())));
    }
    for (k, x) in xc.iter().enumerate() {
        let mag = 10f64.powf(vpa.mag_db[k] / 20.0);
        let ph = vpa.phase_deg[k].to_radians();
        let v = (mag * ph.cos(), mag * ph.sin());
        // current into pin a: the source node IN is at 1 V (0 deg); R1 is between IN and PA
        let y = ((1.0 - v.0) / BENCH_R, -v.1 / BENCH_R);
        if std::env::var_os("BSPICE_EQUIV_DEBUG").is_some() && (k == 0 || k == xc.len() - 1) {
            eprintln!(
                "  ac pair {}-{} short={short} f={:.3e}: vendor=({:.6e},{:.6e}) engine=({:.6e},{:.6e}) V(PA)={:.4}e({:.1}deg)",
                a + 1,
                b + 1,
                acr.f.get(k).copied().unwrap_or(0.0),
                x.0,
                x.1,
                y.0,
                y.1,
                mag,
                vpa.phase_deg[k]
            );
        }
        let d = ((y.0 - x.0).powi(2) + (y.1 - x.1).powi(2)).sqrt();
        let xm = cx_mag(x);
        let e = d / (xm + 1e-3 * xmaxc + 1e-15);
        if e > out.ac {
            out.ac = e;
            out.worst_ac = format!("pins {}-{} at {:.3e} Hz{}", a + 1, b + 1, acr.f.get(k).copied().unwrap_or(0.0), if short { " (other pins grounded)" } else { "" });
        }
        let es = d / (xm + 1e-6 * xmaxc + 1e-15);
        if es > out.ac_strict {
            out.ac_strict = es;
        }
    }
    Ok(())
}

// -------------------------------------------------------------------------------------------------------- fit

/// Why the bench failed for the record: not a magnetic model (the next family handles it), an over-limit candidate
/// (the record is returned with `over_limit`), or no record.
fn why_set(why: &mut Option<String>, msg: impl Into<String>) {
    *why = Some(msg.into());
}

/// The raw vendor text uses something only the converted text carries: an `.END` inside the definition (ngspice then
/// stops reading there), `.backanno`, or LTspice's `Rser=` / `Rpar=` / `Cpar=` on an L or C. Running the vendor bench
/// on it would fail; the converted text is tried directly.
fn raw_needs_conversion(deck: &crate::deck::Deck) -> bool {
    for raw in &deck.lines {
        for l in raw.lines() {
            let s = l.trim();
            if s.is_empty() || s.starts_with('*') {
                continue;
            }
            let low = s.to_ascii_lowercase();
            if low.starts_with(".backanno") || (low.starts_with(".end") && !low.starts_with(".ends")) {
                return true;
            }
            if low.starts_with('.') {
                continue;
            }
            if low.starts_with('l') || low.starts_with('c') {
                if low.contains("rser=") || low.contains("rpar=") || low.contains("cpar=") {
                    return true;
                }
            }
        }
    }
    false
}

fn try_magnetics(job: &EquivJob, rig: &mut PinRig, names: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
    let dbg = std::env::var_os("BSPICE_EQUIV_DEBUG").is_some();
    if dbg {
        eprintln!("magnetics[{}]: enter mode={:?} kind={} pins={}", job.id, rig.mode, job.kind, names.len());
    }
    let flat: FlatNet = match flatten(rig.deck, &rig.model) {
        Ok(f) => f,
        Err(e) => {
            let FlatErr { msg, magnetic } = e;
            if dbg {
                eprintln!("magnetics[{}]: flatten error (magnetic={magnetic}): {msg}", job.id);
            }
            // an instance argument naming a parameter that the model does not define (the AT10000 templates pass
            // `Ly=Lx` with no Lx anywhere): the vendor text leaves the inductance to the caller; the converter drops
            // the argument and ngspice runs the callee's default (1 H). Only the tap ratio is a part value, so the
            // model is not shipped as a 1 H coil.
            if magnetic && msg.starts_with("instance parameter ") && msg.ends_with(" is not a constant") {
                why_set(
                    why,
                    format!(
                        "magnetics: {msg}: the vendor text passes an instance parameter that is not defined in the model (the inductance is left to the caller); ngspice would run the converter's default, which is not a part value"
                    ),
                );
                return Ok(None);
            }
            if magnetic {
                // a coupled-inductor / line model the reader could not take: name the reason. When the raw deck
                // cannot be read, let the converted text be tried (the driver only tries it after a failed fit).
                if rig.mode == crate::ng::Mode::Ltpsa {
                    return Err(NgFail { kind: "run".into(), message: format!("magnetics: {msg}"), deck_line: None, lines: vec![], fatal: false });
                }
                why_set(why, format!("magnetics: {msg}"));
            }
            return Ok(None);
        }
    };
    if flat.pins.len() != names.len() {
        why_set(why, format!("magnetics: {} pins in the deck, {} in the catalog", flat.pins.len(), names.len()));
        return Ok(None);
    }
    if flat.expr_nodes > 0 {
        // the model picks a node with LTspice's if() / ?: (e.g. `C1 21 {if(DY,-1,22)}`): ngspice evaluates such a
        // node expression at top level but not inside a subcircuit, where it becomes an unnamed node, so the vendor
        // model cannot be run as written; the translation resolves the selector correctly and would run the intended
        // network, but there is nothing to measure it against
        why_set(
            why,
            format!(
                "magnetics: the vendor text chooses {} node(s) with an if() / ?: expression; ngspice does not evaluate node expressions inside a subcircuit (it makes an unnamed node), so the vendor model cannot be run as written",
                flat.expr_nodes
            ),
        );
        return Ok(None);
    }
    let claimed = flat.has_k || flat.has_o;
    let net = match build(&flat) {
        Ok(n) => n,
        Err(msg) => {
            if dbg {
                eprintln!("magnetics[{}]: build error: {msg}", job.id);
            }
            why_set(why, format!("magnetics: {msg}"));
            return Ok(None);
        }
    };
    // No K and no O: the network family handles an ordinary R/L/C/T network. Claim it only when the engine cannot
    // hold it at DC without a reference on a node that has no DC path (a tap capacitor's node).
    if !claimed && net.dc_refs.is_empty() {
        if dbg {
            eprintln!("magnetics[{}]: no K/O and no DC-floating node: not magnetic", job.id);
        }
        return Ok(None);
    }
    if rig.mode == crate::ng::Mode::Ltpsa && raw_needs_conversion(rig.deck) {
        if dbg {
            eprintln!("magnetics[{}]: the raw text needs conversion (.END inside a definition, .backanno or L/C Rser/Rpar/Cpar): trying the converted text", job.id);
        }
        return Err(NgFail {
            kind: "run".into(),
            message: "magnetics: the raw text needs conversion (.END inside a definition, .backanno or L/C Rser/Rpar/Cpar)".into(),
            deck_line: None,
            lines: vec![],
            fatal: false,
        });
    }
    if dbg {
        eprintln!(
            "magnetics[{}]: {} units ({} on one core, {} matrices, {} T, {} O, {} dc refs), {} nodes",
            job.id,
            net.units.len(),
            net.rank1,
            net.matrices,
            net.n_tline,
            net.n_ltra,
            net.dc_refs.len(),
            net.nodes
        );
    }
    let equiv = equiv_value(&net);
    if let Some(p) = std::env::var_os("BSPICE_MAG_DUMP") {
        crate::ng::dump_file(std::path::Path::new(&p), &serde_json::to_string_pretty(&equiv).unwrap_or_default());
    }
    let c = match check(rig, &net, names, &equiv) {
        Ok(c) => c,
        Err(CheckFail::Ng(e)) => {
            if dbg {
                eprintln!("magnetics[{}]: bench ngspice failure fatal={} dead={}: {}", job.id, e.fatal, rig.dead, e.message.chars().take(140).collect::<String>());
            }
            // the raw deck may not run where the converted text does: let the driver try the converted text
            if !e.fatal && !rig.dead && rig.mode == crate::ng::Mode::Ltpsa {
                return Err(e);
            }
            if e.fatal || rig.dead {
                return Err(e);
            }
            why_set(why, format!("magnetics-bench: {}", e.message.chars().take(140).collect::<String>()));
            return Ok(None);
        }
        Err(CheckFail::Msg(m)) => {
            if dbg {
                eprintln!("magnetics[{}]: bench error: {m}", job.id);
            }
            why_set(why, format!("magnetics-engine: {m}"));
            return Ok(None);
        }
    };
    if dbg {
        eprintln!(
            "magnetics[{}]: check dc={:.5} ac={:.5} ac_strict={:.5} pairs={}/{} worst_dc={} worst_ac={}",
            job.id, c.dc, c.ac, c.ac_strict, c.pairs, c.all_pairs, c.worst_dc, c.worst_ac
        );
    }
    if c.pairs == 0 {
        why_set(why, "magnetics: no pin pair could be driven");
        return Ok(None);
    }
    let over = c.dc > MAX_DC_ERR || c.ac > MAX_AC_ERR;
    let shape = describe(&net, names);
    // the full bench description, the skipped configurations and the over-limit diagnosis stay in `detail`
    let mut detail = format!(
        "{shape}: the vendor's own network in the live engine ({} units) matches the vendor model in ngspice within {} DC (every pin pair, +-{} V through {} Ohm, other pins open and grounded) and {} AC (zero bias, 1 kHz to 100 MHz, the same two terminations)",
        net.units.len(),
        pct(c.dc),
        VMAX,
        BENCH_R,
        pct(c.ac)
    );
    if c.pairs < c.all_pairs {
        detail += &format!(" ({} of {} pin pairs checked)", c.pairs, c.all_pairs);
    }
    if c.skipped > 0 {
        detail += &format!(
            "; {} of {} pair/configurations skipped because ngspice itself could not solve the vendor model there (a zero-resistance DC loop of an ideal line with the other pins grounded)",
            c.skipped,
            c.pairs * 2
        );
    }
    if c.rshunt || !net.dc_refs.is_empty() {
        detail += &format!("; {} internal node{} with no DC path {} referenced through 1 T Ohm to ground (as ngspice's `rshunt` in the bench)", net.dc_refs.len(), if net.dc_refs.len() == 1 { "" } else { "s" }, if net.dc_refs.len() == 1 { "is" } else { "are" });
    }
    if over {
        detail += &format!(
            "; over the limit: DC limit {} / AC limit {} (worst {} at {}; worst AC {} at {})",
            pct(MAX_DC_ERR),
            pct(MAX_AC_ERR),
            pct(c.dc),
            c.worst_dc,
            pct(c.ac),
            c.worst_ac
        );
    }
    // the short text a user reads: the source, the shape in words and the two measured errors
    let mut user = HowText::new("Built from the vendor model");
    let mut shape: Vec<String> = vec![];
    if net.rank1 > 0 {
        shape.push(format!("{} coupled set{} on one core", net.rank1, if net.rank1 == 1 { "" } else { "s" }));
    }
    if net.matrices > 0 {
        shape.push(format!("{} inductance matri{}", net.matrices, if net.matrices == 1 { "x" } else { "ces" }));
    }
    if net.n_tline > 0 {
        shape.push(format!("{} lossless line{}", net.n_tline, if net.n_tline == 1 { "" } else { "s" }));
    }
    if net.n_ltra > 0 {
        shape.push(format!("{} lossy line{}", net.n_ltra, if net.n_ltra == 1 { "" } else { "s" }));
    }
    if !shape.is_empty() {
        user.figure(shape.join(", "));
    }
    user.figure(format!("DC error {}", pct(c.dc)));
    user.figure(format!("AC error {}", pct(c.ac)));
    Ok(Some(EquivOut {
        id: job.id.clone(),
        mpn: job.mpn.clone(),
        kind: job.kind.clone(),
        status: "fit".into(),
        family: "magnetics".into(),
        equiv: Some(equiv),
        err: sig(c.dc),
        max: sig(c.ac),
        band: (0.0, 0.0),
        how: user.how(),
        detail,
        limit: 0.0,
        over_limit: over,
        ..Default::default()
    }))
}

fn sig(x: f64) -> f64 {
    if !x.is_finite() || x == 0.0 {
        return x;
    }
    format!("{x:.3e}").parse().unwrap_or(x)
}

/// The magnetics family: vendor subcircuits whose live equivalent is a coupled-inductor / transmission-line network
/// of the engine's own parts (`xfmr_wdg`, `ind_matrix`, `tline`, `ind`, `cap`, `res`).
pub struct MagneticsFamily;

impl Family for MagneticsFamily {
    /// The vendor's own network is exact: a block fit is taken instead when this network fits as well.
    fn yields_to_network(&self) -> bool {
        true
    }

    /// A part with a line or a winding beside other electronics is the network family's, on the original text.
    fn retries_converted(&self) -> bool {
        true
    }

    fn name(&self) -> &'static str {
        "magnetics"
    }

    fn applies(&self, job: &EquivJob, pins: &[String]) -> bool {
        // every coupled-inductor / lossy-line model of the catalogue is an "other" kind; a model that turns out
        // not to be magnetic is refused in `fit` before any ngspice run
        job.mode != "nport" && job.kind == "other" && (3..=64).contains(&pins.len())
    }

    fn fit(&self, job: &EquivJob, rig: &mut PinRig, pins: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
        try_magnetics(job, rig, pins, why)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deck::Deck;

    fn deck(text: &str) -> Deck {
        let mut d = Deck::default();
        for l in text.lines() {
            d.push(l, None);
        }
        d
    }

    #[test]
    fn a_paired_coupling_becomes_one_transformer_with_the_matrix_it_represents() {
        // L1 = 10 mH, L2 = 40 mH, k = 0.8: L = [[10m, 16m], [16m, 40m]]
        let d = deck(".subckt X a b c d\nL1 a b 10m\nL2 c d 40m\nK1 L1 L2 0.8\n.ends\n");
        let f = flatten(&d, "X").unwrap();
        let n = build(&f).unwrap();
        assert_eq!((n.rank1, n.matrices, n.n_ind), (1, 0, 0), "{n:?}");
        let u = &n.units[0];
        assert_eq!(u.ty, "xfmr_wdg");
        let al = u.p["al"].as_f64().unwrap();
        let ws = u.p["windings"].as_array().unwrap();
        assert_eq!(ws.len(), 2);
        // winding 0 is the larger inductance: c = (0.8, 1) and turns = c_i sqrt(L_i / L_ref) = (0.8, 0.5), al = 40 mH
        assert!((al - 40e-3).abs() < 1e-12);
        let t0 = ws[0]["turns"][0].as_f64().unwrap();
        let t1 = ws[1]["turns"][0].as_f64().unwrap();
        let l0 = ws[0]["llk"].as_f64().unwrap();
        let l1 = ws[1]["llk"].as_f64().unwrap();
        assert!((t0 - 0.8).abs() < 1e-12, "turns0 {t0}");
        assert!((t1 - 0.5).abs() < 1e-12, "turns1 {t1}");
        assert!((l0 - (1.0 - 0.64) * 40e-3).abs() < 1e-12, "llk0 {l0}");
        assert!(l1.abs() < 1e-15, "llk1 {l1}");
        // the represented matrix: al * v_i v_j + llk on the diagonal, v = signed turns
        let v = [t0, t1];
        assert!((al * v[0] * v[0] + l0 - 40e-3).abs() < 1e-12);
        assert!((al * v[0] * v[1] - 0.8 * (40e-3f64 * 10e-3).sqrt()).abs() < 1e-12);
        assert!((al * v[1] * v[1] + l1 - 10e-3).abs() < 1e-12);
    }

    #[test]
    fn an_equal_coupling_of_three_windings_is_one_core_and_unequal_k_needs_the_matrix() {
        // all k = 0.5: c_i = sqrt(0.5) -> one xfmr_wdg
        let d = deck(".subckt X a b c d e f\nL1 a b 1m\nL2 c d 2m\nL3 e f 3m\nK1 L1 L2 L3 0.5\n.ends\n");
        let n = build(&flatten(&d, "X").unwrap()).unwrap();
        assert_eq!((n.rank1, n.matrices), (1, 0), "{n:?}");
        let u = &n.units[0];
        assert_eq!(u.ty, "xfmr_wdg");
        let al = u.p["al"].as_f64().unwrap();
        let ws = u.p["windings"].as_array().unwrap();
        let s = 0.5f64.sqrt();
        // winding 0 is L3 = 3 mH: turns = |c_i| sqrt(L_i / L_ref), c_i = sqrt(0.5)
        for (pos, l) in [3e-3f64, 1e-3, 2e-3].iter().enumerate() {
            let t = ws[pos]["turns"][0].as_f64().unwrap();
            assert!((t - s * (*l / 3e-3).sqrt()).abs() < 1e-12, "pos {pos} turns {t}");
            let llk = ws[pos]["llk"].as_f64().unwrap();
            assert!((llk - (1.0 - 0.5) * *l).abs() < 1e-12, "pos {pos} llk {llk}");
        }
        assert!((al - 3e-3).abs() < 1e-15);
        // unequal: k12 = k13 = k23? no: k12 = 0.9, k13 = 0.8, k23 = 0.7 -> matrix
        let d = deck(".subckt Y a b c d e f\nL1 a b 1m\nL2 c d 2m\nL3 e f 3m\nK12 L1 L2 0.9\nK13 L1 L3 0.8\nK23 L2 L3 0.7\n.ends\n");
        let n = build(&flatten(&d, "Y").unwrap()).unwrap();
        assert_eq!((n.rank1, n.matrices), (0, 1), "{n:?}");
        let u = n.units.iter().find(|u| u.ty == "ind_matrix").unwrap();
        let rows = u.p["l"].as_array().unwrap();
        assert_eq!(rows.len(), 3);
        // the matrix rows follow the same winding order as a one-core set: the largest inductance first,
        // so row 0 is L3 = 3 mH, row 1 is L1 = 1 mH and row 2 is L2 = 2 mH
        let d = [3e-3f64, 1e-3, 2e-3];
        for i in 0..3 {
            assert!((rows[i][i].as_f64().unwrap() - d[i]).abs() < 1e-15, "diag {i}");
        }
        let m = |i: usize, j: usize, k: f64| k * (d[i] * d[j]).sqrt();
        // K13 = 0.8 (L1-L3), K23 = 0.7 (L2-L3), K12 = 0.9 (L1-L2)
        assert!((rows[0][1].as_f64().unwrap() - m(0, 1, 0.8)).abs() < 1e-15);
        assert!((rows[0][2].as_f64().unwrap() - m(0, 2, 0.7)).abs() < 1e-15);
        assert!((rows[1][2].as_f64().unwrap() - m(1, 2, 0.9)).abs() < 1e-15);
        assert!((rows[1][0].as_f64().unwrap() - m(0, 1, 0.8)).abs() < 1e-15);
        assert!((rows[2][0].as_f64().unwrap() - m(0, 2, 0.7)).abs() < 1e-15);
        assert!((rows[2][1].as_f64().unwrap() - m(1, 2, 0.9)).abs() < 1e-15);
        // the correlation matrix is positive definite (minor 0.36, determinant 0.068)
        assert_eq!(n.nonpd, 0);
    }

    #[test]
    fn a_line_becomes_a_tline_with_the_same_z0_and_delay_and_an_ltra_the_same_lossy_line() {
        let d = deck(".subckt X a b c d\nT1 a b c d Z0=150 TD=1n\n.ends\n");
        let n = build(&flatten(&d, "X").unwrap()).unwrap();
        let u = n.units.iter().find(|u| u.ty == "tline").unwrap();
        assert!((u.p["z0"].as_f64().unwrap() - 150.0).abs() < 1e-12);
        assert!((u.p["td"].as_f64().unwrap() - 1e-9).abs() < 1e-20);
        assert_eq!(u.p["rref"].as_f64().unwrap(), 0.0);
        // a lossless T line keeps the line's own 2-port DC limit (no `ltra_dc`)
        assert!(u.p.get("ltra_dc").is_none());
        // LTRA: R = 0.1 ohm/m, L = 250 nH/m, C = 100 pF/m, LEN = 500 m -> Z0 = 50, TD = 2.5 us, r = 0.1, g = 0, len = 500
        let d = deck(".subckt Y a b c d\nO1 a b c d LOSSY\n.model LOSSY LTRA(R=0.1 L=250n C=100p G=0 LEN=500)\n.ends\n");
        let n = build(&flatten(&d, "Y").unwrap()).unwrap();
        let u = n.units.iter().find(|u| u.ty == "tline").unwrap();
        assert!((u.p["z0"].as_f64().unwrap() - 50.0).abs() < 1e-9, "{:?}", u.p);
        assert!((u.p["td"].as_f64().unwrap() - 2.5e-6).abs() < 1e-15, "{:?}", u.p);
        assert!((u.p["r"].as_f64().unwrap() - 0.1).abs() < 1e-12);
        assert_eq!(u.p["g"].as_f64().unwrap(), 0.0);
        assert!((u.p["len"].as_f64().unwrap() - 500.0).abs() < 1e-12);
        // the O/LTRA DC model is SPICE's, not the line's 2-port DC limit
        assert_eq!(u.p["ltra_dc"].as_f64(), Some(1.0), "{:?}", u.p);
        assert_eq!(n.n_ltra, 1);
        // a lossy line with a shunt G keeps the lossy 2-port DC limit (`ltra_dc` is the constant-R O DC model only)
        let d = deck(".subckt Z a b c d\nO1 a b c d LOSSY\n.model LOSSY LTRA(R=0.1 L=250n C=100p G=1m LEN=500)\n.ends\n");
        let n = build(&flatten(&d, "Z").unwrap()).unwrap();
        let u = n.units.iter().find(|u| u.ty == "tline").unwrap();
        assert!(u.p.get("ltra_dc").is_none(), "{:?}", u.p);
        assert_eq!(u.p["g"].as_f64().unwrap(), 1e-3);
        assert_eq!(n.n_ltra, 1);
    }

    #[test]
    fn a_capacitor_only_internal_node_gets_a_dc_reference_and_a_plain_network_does_not() {
        // tapped coil: L 1-3, C from 1 and 3 to 2a, C from 2a to 2: 2a has no DC path
        let d = deck(".subckt AT 1 2 3\nL1 1 3 6.2u Rser=0.1\nC1 1 2a 150p\nC2 2a 3 47p\nC3 2a 2 33p\n.ends\n");
        let n = build(&flatten(&d, "AT").unwrap()).unwrap();
        assert_eq!(n.dc_refs.len(), 1);
        assert!(n.units.iter().any(|u| u.ty == "res" && u.p["r"].as_f64() == Some(DC_REF)));
        // a plain RC network: no floating node
        let d = deck(".subckt RC 1 2 3\nR1 1 2 1k\nC1 2 3 1u\n.ends\n");
        let n = build(&flatten(&d, "RC").unwrap()).unwrap();
        assert!(n.dc_refs.is_empty());
        assert!(!n.units.iter().any(|u| u.ty == "res" && u.p["r"].as_f64() == Some(DC_REF)));
    }

    /// Debug helper: run the engine bench on a record dumped by `BSPICE_MAG_DUMP` for one pair and print the AC
    /// node voltages at 1 kHz and the pin current (ignored: no test runs it).
    #[test]
    #[ignore]
    fn debug_bench_record() {
        let path = std::env::var("BSPICE_MAG_REC").expect("BSPICE_MAG_REC");
        let rec: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let npins: usize = std::env::var("BSPICE_MAG_PINS").map(|s| s.parse().unwrap()).unwrap_or(4);
        let a: usize = std::env::var("BSPICE_MAG_A").map(|s| s.parse().unwrap()).unwrap_or(0);
        let b: usize = std::env::var("BSPICE_MAG_B").map(|s| s.parse().unwrap()).unwrap_or(1);
        let short = std::env::var("BSPICE_MAG_SHORT").map(|s| s == "1").unwrap_or(false);
        let c = bench_circuit(&rec, npins, a, b, short).unwrap();
        if std::env::var_os("BSPICE_MAG_DEBUG_CIRCUIT").is_some() {
            for p in &c.parts {
                println!("part {} kind={} nets={:?} p={:?}", p.id, p.kind, p.nets, p.p);
            }
            for (k, n) in c.nets.iter().enumerate() {
                println!("net {k} = {}", n.name);
            }
        }
        let f1: f64 = std::env::var("BSPICE_MAG_F1").ok().and_then(|v| v.parse().ok()).unwrap_or(1e3);
        let f2: f64 = std::env::var("BSPICE_MAG_F2").ok().and_then(|v| v.parse().ok()).unwrap_or(1e9);
        let acr = bs_engine::analysis::ac(&c, "V1", f1, f2, 1).unwrap();
        for (k, &f) in acr.f.iter().enumerate() {
            if let Some(s) = acr.get("V(PA)") {
                let m = 10f64.powf(s.mag_db[k] / 20.0);
                let ph = s.phase_deg[k].to_radians();
                let v = (m * ph.cos(), m * ph.sin());
                let i = ((1.0 - v.0) / BENCH_R, -v.1 / BENCH_R);
                println!("f={f:.3e} V(PA)=({:.6e},{:.6e}) I=({:.6e},{:.6e})", v.0, v.1, i.0, i.1);
            }
        }
        if std::env::var_os("BSPICE_MAG_DEBUG_CIRCUIT").is_some() {
            for s in &acr.series {
                println!("{}: first={:.6e}", s.name, s.mag_db[0]);
            }
        }
        let w = bs_engine::analysis::dc_sweep(&c, "V1", -5.0, 5.0, 2.5).unwrap();
        for s in &w.series {
            if s.name.starts_with("I(") {
                println!("{}: {:?}", s.name, s.values);
            }
        }
        // input impedance seen from pin a
        let vpa = acr.get("V(PA)").unwrap();
        let m = 10f64.powf(vpa.mag_db[0] / 20.0);
        let ph = vpa.phase_deg[0].to_radians();
        let v = (m * ph.cos(), m * ph.sin());
        let i = ((1.0 - v.0) / BENCH_R, -v.1 / BENCH_R);
        let z = (v.0 * i.0 + v.1 * i.1) / (i.0 * i.0 + i.1 * i.1);
        println!("Zin = {:.6} + j{:.6}", z, (v.1 * i.0 - v.0 * i.1) / (i.0 * i.0 + i.1 * i.1));
    }

    fn ltra_test_rig(d: &Deck) -> PinRig<'_> {
        PinRig { deck: d, mode: crate::ng::Mode::Ltpsa, model: "rgtest".into(), nodes: vec![], timeout: std::time::Duration::from_secs(30), dead: false, params: vec![], gentle: false }
    }

    fn ltra_test_job() -> EquivJob {
        EquivJob { id: "rgtest".into(), mpn: "RG-TEST".into(), kind: "other".into(), path: std::path::PathBuf::new(), line: 0, native_only: false, mode: "multi".into() }
    }

    fn rgtest_deck(r: f64) -> Deck {
        deck(&format!(".subckt rgtest 1 2 3 4\nO1 1 2 3 4 LOSSY\n.model LOSSY LTRA(R={r} L=377.95n C=164.04p G=0 LEN=0.3048)\n.ends\n"))
    }

    /// RG-64A's line in the magnetics bench: the DC error that was 4.64e9 % (open / isolated reference pins of the
    /// line's 2-port DC limit against ngspice's O element) is now inside the limits with `ltra_dc = 1`, and the DC
    /// bench still catches a series resistance off by 2x or 10x.
    #[test]
    fn an_ltra_line_fits_the_dc_bench_with_the_spice_o_dc_model_and_a_wrong_r_is_caught() {
        bs_ngspice::require_ngspice!();
        let d = rgtest_deck(0.25382);
        let names: Vec<String> = ["1", "2", "3", "4"].iter().map(|s| s.to_string()).collect();
        let mut rig = ltra_test_rig(&d);
        let mut why = None;
        let o = try_magnetics(&ltra_test_job(), &mut rig, &names, &mut why).unwrap_or_else(|f| panic!("ngspice: {}", f.message)).unwrap_or_else(|| panic!("no magnetics fit: {why:?}"));
        assert_eq!((o.status.as_str(), o.family.as_str()), ("fit", "magnetics"), "{}", o.detail);
        assert!(!o.over_limit, "{}", o.detail);
        assert!(o.err.is_finite() && o.err <= MAX_DC_ERR, "DC error {} over {}: {}", o.err, MAX_DC_ERR, o.detail);
        assert!(o.max.is_finite() && o.max <= MAX_AC_ERR, "AC error {} over {}: {}", o.max, MAX_AC_ERR, o.detail);
        let eq = o.equiv.expect("equiv record");
        let u = eq["units"].as_array().unwrap().iter().find(|u| u["type"] == "tline").expect("tline unit");
        assert_eq!(u["p"]["ltra_dc"].as_f64(), Some(1.0), "{u}");
        assert_eq!(u["p"]["rref"].as_f64(), Some(0.0), "{u}");
        // a wrong series resistance must fail the DC bench (the bench checks the DC path, not only the AC fit): the
        // 2-wire loops carry 5 V / (1 + R len) and 5 V / (1 + R len + 50), so 2x or R/10 is several percent off
        for (factor, what) in [(2.0, "2x R"), (0.1, "R / 10")] {
            let flat = flatten(&d, "rgtest").unwrap();
            let mut net = build(&flat).unwrap();
            {
                let u = net.units.iter_mut().find(|u| u.ty == "tline").unwrap();
                let r = u.p["r"].as_f64().unwrap();
                u.p.insert("r".into(), json!(r * factor));
            }
            let equiv = equiv_value(&net);
            let mut rig = ltra_test_rig(&d);
            let c = match check(&mut rig, &net, &names, &equiv) {
                Ok(c) => c,
                Err(CheckFail::Ng(f)) => panic!("ngspice ({what}): {}", f.message),
                Err(CheckFail::Msg(m)) => panic!("check ({what}): {m}"),
            };
            assert!(c.dc > MAX_DC_ERR, "{what} must fail the DC bench: dc = {} (limit {})", c.dc, MAX_DC_ERR);
        }
    }

    #[test]
    fn zero_valued_inductors_short_and_decouple() {
        // L3 = 0 in a coupling: the coupling is vacuous, L3 is a short, L1/L2 stay independent
        let d = deck(".subckt X a b c\nL1 a b 1m\nL3 c b 0\nK1 L1 L3 0.5\n.ends\n");
        let n = build(&flatten(&d, "X").unwrap()).unwrap();
        assert_eq!((n.k_sets, n.rank1, n.matrices), (0, 0, 0), "{n:?}");
        assert!(n.units.iter().any(|u| u.ty == "vdc" && u.p["v"].as_f64() == Some(0.0)));
        assert!(n.units.iter().any(|u| u.ty == "ind"));
    }
}
