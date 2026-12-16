//! Sparse LU: a pivot order chosen on one set of matrix values must not be kept when the stored factor entries
//! have grown far past those of the ordering's own factorization. Two stale-order cases, measured against dense LU:
//!
//! * AC / noise: the 7-section, 3-conductor cable (the magnetics bench's 5 m cable record: per section 3 coupled
//!   inductors, series R and shunt C; source through 1 ohm, 1 GOhm on the open pins). Ordering at 1 kHz, wrong at
//!   100 MHz: the multipliers stay at 4.6e3 (under MAX_GROWTH = 1e5) while the stored entries grow past 1e5, so the
//!   old rule, which watched the multipliers only, kept the stale order. Reference at 100 MHz (ngspice on the vendor
//!   record and a dense solve): I(vmp) = 8.11e-9 - 6.13e-5j.
//! * Transient: the same cable driven by a 1 V, 10 ns-rise pulse. The DC/OP order is stale for the companion matrix;
//!   the old rule keeps it and the ringing runs to kilovolts (dense: 0.29 V on R4_1), the fixed rule follows dense.
//!
//! The rule measures growth as max(max multiplier |l|, max |U| entry / largest assembled entry): the multipliers
//! are dimensionless and are not divided by the assembled scale, the upper entries are compared with it. It
//! re-orders when that is over MAX_GROWTH and over 100x the growth right after the last ordering.

use bs_engine::matrix::{Lu, Pattern};
use bs_engine::num::C64;
use bs_engine::*;
use std::collections::HashMap;
use std::f64::consts::PI;

const LS: [(f64, f64); 3] = [(5.56e-6, 0.4206), (5.53e-6, 0.4231), (3.71e-6, 0.0856)];
const CS: [(usize, usize, f64); 3] = [(0, 1, 3.33e-11), (0, 2, 4.79e-10), (1, 2, 4.56e-10)];
const KS: [(usize, usize, f64); 3] = [(0, 1, 0.655), (0, 2, 0.828), (1, 2, 0.816)];
const NSEC: usize = 7;

/// The 100 MHz current of the seven-section cable: dense LU and ngspice.
const REF_100M: (f64, f64) = (8.113e-9, -6.132e-5);
/// The ngspice value measured on the same bench.
const NGSPICE_100M: (f64, f64) = (8.1e-9, -6.1e-5);

// ---------------------------------------------------------------------------------------------------------------
// The seven-section cable as a direct MNA (exact K matrix), compared against dense LU
// ---------------------------------------------------------------------------------------------------------------

struct Idx {
    names: HashMap<String, usize>,
    n: usize,
}

impl Idx {
    fn get(&mut self, name: &str) -> usize {
        if name == "0" {
            return 0;
        }
        if let Some(&v) = self.names.get(name) {
            return v;
        }
        self.n += 1;
        self.names.insert(name.to_string(), self.n);
        self.n
    }
    fn fresh(&mut self) -> usize {
        self.n += 1;
        self.n
    }
}

/// One MNA entry: (row, col, conductance, capacitance); its value at w is g + j w c.
type Stamp = (usize, usize, f64, f64);

fn res(st: &mut Vec<Stamp>, a: usize, b: usize, r: f64) {
    let g = 1.0 / r;
    for (x, y, v) in [(a, a, g), (b, b, g), (a, b, -g), (b, a, -g)] {
        if x != 0 && y != 0 {
            st.push((x, y, v, 0.0));
        }
    }
}

fn cap(st: &mut Vec<Stamp>, a: usize, b: usize, c: f64) {
    for (x, y, v) in [(a, a, c), (b, b, c), (a, b, -c), (b, a, -c)] {
        if x != 0 && y != 0 {
            st.push((x, y, 0.0, v));
        }
    }
}

struct Cable {
    n: usize,
    pat: Pattern,
    st: Vec<Stamp>,
    handles: Vec<usize>,
    bv1: usize,
    bvm: usize,
}

impl Cable {
    fn new() -> Cable {
        let mut ix = Idx { names: HashMap::new(), n: 0 };
        let mut st: Vec<Stamp> = vec![];
        let s = ix.get("s");
        let sp = ix.get("sp");
        let p: Vec<usize> = (0..5).map(|k| ix.get(&format!("p{k}"))).collect();
        let bv1 = ix.fresh();
        let bvm = ix.fresh();
        // V1 s 0 ac 1, vmp s sp 0: branch currents enter the + node
        for (x, y, v) in [(bv1, s, 1.0), (s, bv1, 1.0), (bvm, s, 1.0), (bvm, sp, -1.0), (s, bvm, 1.0), (sp, bvm, -1.0)] {
            st.push((x, y, v, 0.0));
        }
        res(&mut st, sp, p[0], 1.0);
        for k in 1..=4 {
            res(&mut st, p[k], 0, 1e9);
        }
        let mut m = vec![vec![0.0f64; 3 * NSEC]; 3 * NSEC];
        let mut br: Vec<(usize, usize, usize)> = vec![];
        let mut a = vec![p[0], p[1], p[2]];
        for sec in 0..NSEC {
            let lout: Vec<usize> = (0..3).map(|_| ix.fresh()).collect();
            for k in 0..3 {
                let idx = 3 * sec + k;
                m[idx][idx] = LS[k].0;
                br.push((a[k], lout[k], idx));
            }
            for (i1, i2, kk) in KS {
                let mm = kk * (LS[i1].0 * LS[i2].0).sqrt();
                m[3 * sec + i1][3 * sec + i2] = mm;
                m[3 * sec + i2][3 * sec + i1] = mm;
            }
            let rout: Vec<usize> = if sec == NSEC - 1 { vec![p[3], p[4], 0] } else { (0..3).map(|_| ix.fresh()).collect() };
            for k in 0..3 {
                res(&mut st, lout[k], rout[k], LS[k].1);
            }
            for (i1, i2, c) in CS {
                cap(&mut st, a[i1], a[i2], c);
            }
            a = rout;
        }
        let lb: Vec<usize> = (0..3 * NSEC).map(|_| ix.fresh()).collect();
        for &(aa, bb, idx) in &br {
            let b = lb[idx];
            for (x, y, v) in [(b, aa, 1.0), (b, bb, -1.0), (aa, b, 1.0), (bb, b, -1.0)] {
                st.push((x, y, v, 0.0));
            }
            for l in 0..3 * NSEC {
                if m[idx][l] != 0.0 {
                    st.push((b, lb[l], 0.0, -m[idx][l]));
                }
            }
        }
        let n = ix.n;
        let mut pat = Pattern::new();
        let handles: Vec<usize> = st.iter().map(|&(r, c, _, _)| pat.entry(r, c)).collect();
        Cable { n, pat, st, handles, bv1, bvm }
    }

    /// The MNA values and right-hand side at `f` Hz.
    fn at(&self, f: f64) -> (Vec<C64>, Vec<C64>) {
        let w = 2.0 * PI * f;
        let mut vals = vec![C64::new(0.0, 0.0); self.pat.len()];
        for (h, &(_, _, g, c)) in self.handles.iter().zip(&self.st) {
            vals[*h] += C64::new(g, w * c);
        }
        let mut rhs = vec![C64::new(0.0, 0.0); self.n + 1];
        rhs[self.bv1] = C64::new(1.0, 0.0);
        (vals, rhs)
    }

    /// The same MNA with the capacitances replaced by conductances that grow with the swept bias `u`:
    /// A(u) = G + u C. This is the real-valued family of a DC sweep in which device conductances turn on (and,
    /// with u = 1/h, the transient companion matrix); it is the same stale-order situation without the phase.
    fn at_u(&self, u: f64) -> (Vec<f64>, Vec<f64>) {
        let mut vals = vec![0.0f64; self.pat.len()];
        for (h, &(_, _, g, c)) in self.handles.iter().zip(&self.st) {
            vals[*h] += g + u * c;
        }
        let mut rhs = vec![0.0f64; self.n + 1];
        rhs[self.bv1] = 1.0;
        (vals, rhs)
    }

    /// Normwise residual ratio |b - A x| / (|| |A||x| || + ||b||) of a solution x at f.
    fn residual_ratio(&self, f: f64, x: &[C64]) -> f64 {
        let (vals, b0) = self.at(f);
        let mut r = vec![C64::default(); self.n + 1];
        let mut s = vec![0.0f64; self.n + 1];
        for i in 1..=self.n {
            r[i] = b0[i];
            s[i] = b0[i].norm();
        }
        for h in 1..self.pat.pos.len() {
            let (row, col) = self.pat.pos[h];
            r[row] -= vals[h] * x[col];
            s[row] += vals[h].norm() * x[col].norm();
        }
        let mut rn = 0.0f64;
        let mut sn = 0.0f64;
        for i in 1..=self.n {
            rn = rn.max(r[i].norm());
            sn = sn.max(s[i]);
        }
        rn / (sn + 1e-300)
    }

    /// Sparse (one ordering from 1 kHz on, as the AC loop does) and dense LU currents I(vmp), per frequency.
    fn sweep(&self, freqs: &[f64]) -> Vec<(f64, C64, C64)> {
        let mut ls: Lu<C64> = Lu::new_sparse(self.n, &self.pat);
        let mut ld: Lu<C64> = Lu::new_dense(self.n, &self.pat);
        let mut out = vec![];
        for &f in freqs {
            let (vals, rhs) = self.at(f);
            let mut bs = rhs.clone();
            ls.factor(&vals).expect("sparse factor");
            ls.solve(&mut bs);
            let mut bd = rhs.clone();
            ld.factor(&vals).expect("dense factor");
            ld.solve(&mut bd);
            out.push((f, bs[self.bvm], bd[self.bvm]));
        }
        out
    }

    /// Sparse (one ordering from the far-off bias on) and dense LU currents I(vmp) for A(u) = G + u C.
    fn sweep_u(&self, us: &[f64]) -> Vec<(f64, f64, f64)> {
        let mut ls: Lu<f64> = Lu::new_sparse(self.n, &self.pat);
        let mut ld: Lu<f64> = Lu::new_dense(self.n, &self.pat);
        let mut out = vec![];
        for &u in us {
            let (vals, rhs) = self.at_u(u);
            let mut bs = rhs.clone();
            ls.factor(&vals).expect("sparse factor");
            ls.solve(&mut bs);
            let mut bd = rhs.clone();
            ld.factor(&vals).expect("dense factor");
            ld.solve(&mut bd);
            out.push((u, bs[self.bvm], bd[self.bvm]));
        }
        out
    }
}

fn rel(a: C64, b: C64) -> f64 {
    ((a.re - b.re).hypot(a.im - b.im)) / b.norm().max(1e-300)
}

#[test]
fn seven_section_cable_matches_dense_lu_and_ngspice_at_100mhz() {
    let c = Cable::new();
    assert_eq!(c.n, 69, "the bench has 69 unknowns");
    let freqs = [1e3, 1e4, 1e5, 1e6, 1e7, 1e8];
    let out = c.sweep(&freqs);
    // the dense solve is the reference: it matches the ngspice number at 100 MHz
    let (_, _, dense) = out[5];
    let r = C64::new(REF_100M.0, REF_100M.1);
    assert!(rel(dense, r) < 0.01, "dense LU at 100 MHz: {dense:?} vs {r:?}");
    let ng = C64::new(NGSPICE_100M.0, NGSPICE_100M.1);
    assert!(rel(dense, ng) < 0.02, "dense LU at 100 MHz: {dense:?} vs ngspice {ng:?}");
    // below 10 MHz the 1 kHz order is fine; at 100 MHz it must give the same answer as dense
    for &(f, sp, de) in &out {
        let e = rel(sp, de);
        if f < 1e8 {
            assert!(e < 1e-6, "{f} Hz: sparse {sp:?} vs dense {de:?}: {e:.2e}");
        } else {
            assert!(e < 1e-4, "100 MHz: sparse {sp:?} vs dense {de:?}: {e:.2e}");
        }
    }
    // and its own backward error: |b - A x| against |A||x| + |b| is round-off, not the 1.2e-2 of the stale order
    let mut ls: Lu<C64> = Lu::new_sparse(c.n, &c.pat);
    let (vals, rhs) = c.at(1e8);
    let mut bs = rhs.clone();
    ls.factor(&vals).expect("sparse factor");
    ls.solve(&mut bs);
    let r = c.residual_ratio(1e8, &bs);
    assert!(r < 1e-10, "sparse residual at 100 MHz: {r:.3e}");
}

#[test]
fn cable_conductance_ramp_matches_dense_lu() {
    // A(u) = G + u C: the real-valued family of a DC sweep as device conductances turn on (and the transient
    // companion matrix with u = 1/h). The order is taken at the far-off bias u = 1e-6 and reused as u grows.
    let c = Cable::new();
    let us: Vec<f64> = [1e-6, 1e-3, 1.0, 1e3, 1e6, 1.58e6, 2.51e6, 3.98e6, 6.31e6, 1e7, 1e8, 1e9].to_vec();
    let out = c.sweep_u(&us);
    let mut worst = 0.0f64;
    for &(u, sp, de) in &out {
        let e = (sp - de).abs() / de.abs().max(1e-300);
        worst = worst.max(e);
        if u <= 1e5 {
            assert!(e < 1e-6, "u={u:.2e}: sparse {sp:.6e} vs dense {de:.6e}: {e:.2e}");
        } else {
            assert!(e < 1e-4, "u={u:.2e}: sparse {sp:.6e} vs dense {de:.6e}: {e:.2e}");
        }
    }
    assert!(worst < 1e-4, "worst on the conductance ramp: {worst:.2e}");
}

// ---------------------------------------------------------------------------------------------------------------
// One assembled entry of 1e9 and a stale order whose multipliers pass MAX_GROWTH = 1e5
// ---------------------------------------------------------------------------------------------------------------

/// Growth is `max(max |l|, max |U| / amax)`: the two maxima stay apart. A0 is diagonal-dominant (1e3, 1e3, 1e9)
/// and chooses the order; A1 keeps that pattern and makes the first pivot 1e-13, so the stale order needs a
/// multiplier 1/1e-13 = 1e13 while the stored upper entries stay at 1 (their growth over the 1e9 assembled entry
/// is 1e4). The old rule watched the multipliers and re-orders; dividing the multiplier by the assembled scale
/// would hide it (1e13 / 1e9 = 1e4 < 1e5) and keep a stale order that loses 3-4 digits on x1.
#[test]
fn large_conductance_does_not_hide_a_stale_order() {
    let n = 3usize;
    let mut pat = Pattern::new();
    let h11 = pat.entry(1, 1);
    let h12 = pat.entry(1, 2);
    let h21 = pat.entry(2, 1);
    let h22 = pat.entry(2, 2);
    let h33 = pat.entry(3, 3);
    let mut vals = vec![0.0f64; pat.len()];
    let a0 = |v: &mut Vec<f64>| {
        v[h11] = 1e3;
        v[h12] = 1e-6;
        v[h21] = 1e-6;
        v[h22] = 1e3;
        v[h33] = 1e9;
    };
    let a1 = |v: &mut Vec<f64>| {
        v[h11] = 1e-13;
        v[h12] = 1.0;
        v[h21] = 1.0;
        v[h22] = 1.0;
        v[h33] = 1e9;
    };
    let rhs = [0.0f64, 1.0, 2.0, 1.0];
    let mut ls: Lu<f64> = Lu::new_sparse(n, &pat);
    let mut ld: Lu<f64> = Lu::new_dense(n, &pat);
    a0(&mut vals);
    ls.factor(&vals).expect("factor A0");
    assert_eq!(ls.reorders(), 1, "the first factorization orders the pivots");
    a1(&mut vals);
    ls.factor(&vals).expect("factor A1");
    assert_eq!(
        ls.reorders(),
        2,
        "a 1e13 multiplier must re-order even with a 1e9 assembled entry (element growth 1e4)"
    );
    let mut bs = rhs.to_vec();
    ls.solve(&mut bs);
    let mut bd = rhs.to_vec();
    ld.factor(&vals).expect("dense factor A1");
    ld.solve(&mut bd);
    let err = (bs[1] - bd[1]).abs() / bd[1].abs().max(1e-300);
    // the stale order gives rel 3.1e-4 on x1; a re-order gives the dense answer
    assert!(
        err < 1e-6,
        "sparse x1 {:.12e} vs dense {:.12e}: rel {err:.3e}",
        bs[1],
        bd[1]
    );
}

// ---------------------------------------------------------------------------------------------------------------
// Random ladder and coupled networks, 60..500 unknowns, 1 Hz..1 GHz, against dense LU
// ---------------------------------------------------------------------------------------------------------------

struct Rng(u64);
impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn f(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn logu(&mut self, a: f64, b: f64) -> f64 {
        10f64.powf(a + self.f() * (b - a))
    }
}

struct Net {
    n: usize,
    pat: Pattern,
    st: Vec<Stamp>,
    handles: Vec<usize>,
    src: usize,
}

impl Net {
    fn build(ix: Idx, st: Vec<Stamp>, src: usize) -> Net {
        let mut pat = Pattern::new();
        let handles: Vec<usize> = st.iter().map(|&(r, c, _, _)| pat.entry(r, c)).collect();
        Net { n: ix.n, pat, st, handles, src }
    }
    fn at(&self, f: f64) -> (Vec<C64>, Vec<C64>) {
        let w = 2.0 * PI * f;
        let mut vals = vec![C64::default(); self.pat.len()];
        for (h, &(_, _, g, c)) in self.handles.iter().zip(&self.st) {
            vals[*h] += C64::new(g, w * c);
        }
        let mut rhs = vec![C64::default(); self.n + 1];
        rhs[self.src] = C64::new(1.0, 0.0);
        (vals, rhs)
    }
    fn residual_ratio(&self, f: f64, x: &[C64]) -> f64 {
        let (vals, b0) = self.at(f);
        let mut r = vec![C64::default(); self.n + 1];
        let mut s = vec![0.0f64; self.n + 1];
        for i in 1..=self.n {
            r[i] = b0[i];
            s[i] = b0[i].norm();
        }
        for h in 1..self.pat.pos.len() {
            let (row, col) = self.pat.pos[h];
            let a = vals[h];
            r[row] -= a * x[col];
            s[row] += a.norm() * x[col].norm();
        }
        let mut rn = 0.0f64;
        let mut sn = 0.0f64;
        for i in 1..=self.n {
            rn = rn.max(r[i].norm());
            sn = sn.max(s[i]);
        }
        rn / (sn + 1e-300)
    }
}

fn ladder(rng: &mut Rng, n: usize) -> Net {
    // exactly n unknowns: m node voltages (s, x1..xm), the source branch and B series-inductor branches
    let b_count = n / 4;
    let n_nodes = n - 2 - b_count;
    let mut gaps: Vec<usize> = (0..n_nodes - 1).collect();
    for i in 0..b_count {
        let j = i + (rng.next() as usize) % (gaps.len() - i);
        gaps.swap(i, j);
    }
    let mut has_l = vec![false; n_nodes - 1];
    for &g in &gaps[..b_count] {
        has_l[g] = true;
    }
    let mut ix = Idx { names: HashMap::new(), n: 0 };
    let mut st: Vec<Stamp> = vec![];
    let s = ix.get("s");
    let x0 = ix.get("x1");
    let b1 = ix.fresh();
    for (x, y, v) in [(b1, s, 1.0), (s, b1, 1.0)] {
        st.push((x, y, v, 0.0));
    }
    res(&mut st, s, x0, rng.logu(-1.0, 2.0));
    let nodes: Vec<usize> = (0..n_nodes).map(|k| ix.get(&format!("x{}", k + 1))).collect();
    for k in 0..n_nodes {
        res(&mut st, nodes[k], 0, rng.logu(0.0, 4.0));
        cap(&mut st, nodes[k], 0, rng.logu(-12.0, -7.0));
        if k + 1 < n_nodes {
            res(&mut st, nodes[k], nodes[k + 1], rng.logu(0.0, 4.0));
            cap(&mut st, nodes[k], nodes[k + 1], rng.logu(-13.0, -8.0));
            if has_l[k] {
                let b = ix.fresh();
                let l = rng.logu(-8.0, -3.0);
                for (x, y, v) in [(b, nodes[k], 1.0), (b, nodes[k + 1], -1.0), (nodes[k], b, 1.0), (nodes[k + 1], b, -1.0)] {
                    st.push((x, y, v, 0.0));
                }
                st.push((b, b, 0.0, -l));
            }
        }
    }
    for _ in 0..n_nodes / 8 {
        let a = (rng.next() as usize) % n_nodes;
        let b = (rng.next() as usize) % n_nodes;
        if a != b {
            cap(&mut st, nodes[a], nodes[b], rng.logu(-13.0, -8.0));
        }
    }
    Net::build(ix, st, b1)
}

fn coupled(rng: &mut Rng, want: usize) -> Net {
    // ncond conductors, nsec sections: coupled L matrix (K PD), series R, inter-conductor C
    let ncond = 2 + (rng.next() % 3) as usize;
    let mut nsec = ((want.saturating_sub(ncond + 3) + (3 * ncond) / 2) / (3 * ncond)).max(2);
    while 3 * ncond * nsec + ncond + 3 > 500 && nsec > 2 {
        nsec -= 1;
    }
    let mut ix = Idx { names: HashMap::new(), n: 0 };
    let mut st: Vec<Stamp> = vec![];
    let s = ix.get("s");
    let sp = ix.get("sp");
    let npins = 2 * ncond - 1;
    let p: Vec<usize> = (0..npins).map(|k| ix.get(&format!("p{k}"))).collect();
    let bv1 = ix.fresh();
    let bvm = ix.fresh();
    for (x, y, v) in [(bv1, s, 1.0), (s, bv1, 1.0), (bvm, s, 1.0), (bvm, sp, -1.0), (s, bvm, 1.0), (sp, bvm, -1.0)] {
        st.push((x, y, v, 0.0));
    }
    res(&mut st, sp, p[0], rng.logu(-1.0, 1.0));
    for k in 1..npins {
        res(&mut st, p[k], 0, 1e9);
    }
    let ls: Vec<f64> = (0..ncond).map(|_| rng.logu(-6.5, -4.5)).collect();
    let rho: Vec<f64> = (0..ncond).map(|_| rng.f() * 0.95).collect();
    let rs: Vec<f64> = (0..ncond).map(|_| rng.logu(-2.0, 0.5)).collect();
    let cs: Vec<(usize, usize, f64)> = (0..ncond).flat_map(|a| ((a + 1)..ncond).map(move |b| (a, b))).map(|(a, b)| (a, b, rng.logu(-11.5, -8.5))).collect();
    let mut a: Vec<usize> = (0..ncond).map(|k| p[k]).collect();
    let mut m = vec![vec![0.0f64; ncond * nsec]; ncond * nsec];
    let mut br: Vec<(usize, usize, usize)> = vec![];
    for sec in 0..nsec {
        let lout: Vec<usize> = (0..ncond).map(|_| ix.fresh()).collect();
        for k in 0..ncond {
            let idx = ncond * sec + k;
            m[idx][idx] = ls[k];
            br.push((a[k], lout[k], idx));
        }
        for i1 in 0..ncond {
            for i2 in 0..ncond {
                if i1 != i2 {
                    let kk = rho[i1] * rho[i2];
                    m[ncond * sec + i1][ncond * sec + i2] = kk * (ls[i1] * ls[i2]).sqrt();
                }
            }
        }
        let rout: Vec<usize> = if sec == nsec - 1 {
            let mut r = vec![0usize; ncond];
            for k in 0..ncond - 1 {
                r[k] = p[ncond + k];
            }
            r[ncond - 1] = 0;
            r
        } else {
            (0..ncond).map(|_| ix.fresh()).collect()
        };
        for k in 0..ncond {
            res(&mut st, lout[k], rout[k], rs[k]);
        }
        for &(i1, i2, c) in &cs {
            cap(&mut st, a[i1], a[i2], c);
        }
        a = rout;
    }
    let lb: Vec<usize> = (0..ncond * nsec).map(|_| ix.fresh()).collect();
    for &(aa, bb, idx) in &br {
        let b = lb[idx];
        for (x, y, v) in [(b, aa, 1.0), (b, bb, -1.0), (aa, b, 1.0), (bb, b, -1.0)] {
            st.push((x, y, v, 0.0));
        }
        for l in 0..ncond * nsec {
            if m[idx][l] != 0.0 {
                st.push((b, lb[l], 0.0, -m[idx][l]));
            }
        }
    }
    Net::build(ix, st, bv1)
}

/// Sparse with one ordering from 1 Hz on (as the AC loop runs it), dense at the check frequencies; largest error
/// of x against dense and largest sparse residual over the whole sweep.
fn sweep_net(net: &Net, all: &[f64], check: &[usize]) -> (f64, f64) {
    let mut ls: Lu<C64> = Lu::new_sparse(net.n, &net.pat);
    let mut ld: Lu<C64> = Lu::new_dense(net.n, &net.pat);
    let mut worst = 0.0f64;
    let mut wres = 0.0f64;
    for (k, &f) in all.iter().enumerate() {
        let (vals, rhs) = net.at(f);
        let mut bs = rhs.clone();
        ls.factor(&vals).expect("sparse factor");
        ls.solve(&mut bs);
        if check.contains(&k) {
            let mut bd = rhs.clone();
            ld.factor(&vals).expect("dense factor");
            ld.solve(&mut bd);
            let mut m = 0.0f64;
            let mut d = 0.0f64;
            for i in 1..=net.n {
                m = m.max((bs[i] - bd[i]).norm());
                d = d.max(bd[i].norm());
            }
            worst = worst.max(m / d.max(1e-300));
            wres = wres.max(net.residual_ratio(f, &bs));
        }
    }
    (worst, wres)
}

#[test]
fn random_ladder_and_coupled_networks_match_dense_lu() {
    // 20 networks, 64..496 unknowns: 10 ladders + 10 coupled. The frequencies are the AC loop's 1 Hz..1 GHz grid at
    // 5 points per decade; the sparse solver runs every point (so its re-order history is the AC loop's) and the
    // dense reference is taken at 12 points, including the band where a stale order goes wrong (1.58..10 MHz).
    let all: Vec<f64> = (0..=45).map(|k| 10f64.powf(k as f64 / 5.0)).collect();
    let check_k = [0usize, 15, 30, 31, 32, 33, 34, 35, 37, 38, 40, 45];
    let mut worst = 0.0f64;
    let mut wres = 0.0f64;
    let mut nmin = usize::MAX;
    let mut nmax = 0usize;
    for i in 0..20usize {
        let rng = &mut Rng::new(0x1234_5678u64.wrapping_add(i as u64 * 7919));
        let want = 70 + (i * 420) / 19;
        let net = if i % 2 == 0 { ladder(rng, want) } else { coupled(rng, want) };
        assert!((60..=500).contains(&net.n), "network {i} has {} unknowns", net.n);
        nmin = nmin.min(net.n);
        nmax = nmax.max(net.n);
        let (e, r) = sweep_net(&net, &all, &check_k);
        worst = worst.max(e);
        wres = wres.max(r);
        assert!(e < 1e-4, "network {i} (n={}): sparse vs dense relative error {e:.2e}", net.n);
        assert!(r < 1e-8, "network {i} (n={}): sparse residual {r:.2e}", net.n);
    }
    assert!(nmin >= 60 && nmax <= 500, "sizes {nmin}..{nmax}");
    assert!(worst < 1e-4, "worst sparse-vs-dense error over 20 networks: {worst:.2e}");
    assert!(wres < 1e-8, "worst sparse residual over 20 networks: {wres:.2e}");
    let _ = (nmin, nmax);
}

// ---------------------------------------------------------------------------------------------------------------
// The real engine: an xfmr_multi form of the same cable (each section a 3-winding transformer, k = 0.8),
// 69 unknowns, for AC, noise and transient
// ---------------------------------------------------------------------------------------------------------------

/// Build a circuit from (id, type, pins, params) with labels joining equal pin names (same layout as common::net).
fn build_net(parts: &[(String, &'static str, Vec<String>, String)]) -> Circuit {
    let mut names: Vec<String> = Vec::new();
    let mut ps: Vec<String> = Vec::new();
    let mut labels: Vec<String> = Vec::new();
    let mut x = 0usize;
    let mut gnd_done = false;
    for (id, ty, pins, p) in parts {
        let mut pp = Vec::new();
        for pn in pins {
            x += 1;
            let px = x * 2;
            pp.push(format!("[{px},0]"));
            labels.push(format!("{{\"name\":\"{pn}\",\"at\":[{px},0]}}"));
            if !names.contains(pn) {
                names.push(pn.clone());
            }
            if pn == "0" && !gnd_done {
                gnd_done = true;
                ps.push(format!("{{\"id\":\"GND\",\"type\":\"gnd\",\"pins\":[[{px},0]]}}"));
            }
        }
        let (ty, variant) = match ty.split_once(':') {
            Some((a, b)) => (a, format!(",\"variant\":\"{b}\"")),
            None => (*ty, String::new()),
        };
        ps.push(format!(
            "{{\"id\":\"{id}\",\"type\":\"{ty}\"{variant},\"pins\":[{}],\"p\":{}}}",
            pp.join(","),
            if p.is_empty() { "{}" } else { p.as_str() }
        ));
    }
    let json = format!("{{\"bsc\":1,\"name\":\"cable7x\",\"parts\":[{}],\"wires\":[],\"labels\":[{}]}}", ps.join(","), labels.join(","));
    match load(&json) {
        Ok(c) => c,
        Err(d) => panic!("{d:#?}"),
    }
}

fn xfmr_cable(pulse: bool) -> Circuit {
    let mut parts: Vec<(String, &'static str, Vec<String>, String)> = Vec::new();
    let mut add = |id: String, ty: &'static str, pins: &[&str], p: &str| {
        parts.push((id, ty, pins.iter().map(|s| s.to_string()).collect(), p.to_string()));
    };
    if pulse {
        add("V1".into(), "vpulse", &["s", "0"], r#"{"v1":0,"v2":1,"delay":0,"rise":1e-8,"fall":1e-8,"width":1e-4,"period":2e-4}"#);
    } else {
        add("V1".into(), "vsin", &["s", "0"], r#"{"amp":1,"freq":1e6}"#);
    }
    add("Vmp".into(), "vdc", &["s", "sp"], r#"{"v":0}"#);
    add("R1".into(), "res", &["sp", "p0"], r#"{"r":1}"#);
    for k in 1..=4 {
        add(format!("Rg{k}"), "res", &[&format!("p{k}"), "0"], r#"{"r":1e9}"#);
    }
    let ls = [0.4206, 0.4231, 0.0856];
    let cs = [("C01", 0usize, 1usize, 3.33e-11), ("C02", 0, 2, 4.79e-10), ("C12", 1, 2, 4.56e-10)];
    let mut a: Vec<String> = (0..3).map(|k| format!("p{k}")).collect();
    for sec in 0..7usize {
        let lout: Vec<String> = (0..3).map(|k| format!("L{sec}_{k}")).collect();
        let t = format!("T{sec}");
        add(t, "xfmr_multi:dual", &[&a[0], &lout[0], &a[1], &lout[1], &a[2], &lout[2]], r#"{"lp":5.56e-6,"ratio":0.9973,"ratio2":0.8168,"k":0.8,"rp":0,"rs":0}"#);
        let rout: Vec<String> = if sec == 6 { vec!["p3".into(), "p4".into(), "0".into()] } else { (0..3).map(|k| format!("R{sec}_{k}")).collect() };
        for k in 0..3 {
            add(format!("Rs{sec}_{k}"), "res", &[&lout[k], &rout[k]], &format!("{{\"r\":{}}}", ls[k]));
        }
        for (name, i, j, c) in cs {
            add(format!("{name}_{sec}"), "cap", &[&a[i], &a[j]], &format!("{{\"c\":{c}}}"));
        }
        a = rout;
    }
    build_net(&parts)
}

fn v_series<'a>(w: &'a Waves, name: &str) -> &'a [f64] {
    w.series
        .iter()
        .find(|s| s.name == name)
        .map(|s| s.values.as_slice())
        .unwrap_or_else(|| panic!("no series {name}; have {:?}", w.series.iter().map(|s| &s.name).collect::<Vec<_>>()))
}

#[test]
fn noise_and_ac_reach_the_stale_order_in_the_engine() {
    let c = xfmr_cable(false);
    // AC at 100 MHz: dense reference V(p3) = 2.937021e-3 - 4.971716e-6j (the stale order gives 1.2456e-1 - 7.6e-4j)
    let ac = analysis::ac(&c, "V1", 1.0, 1e9, 5).expect("ac");
    let s = ac.series.iter().find(|s| s.name == "V(p3)").expect("V(p3)");
    let k = ac.f.iter().position(|&f| f == 1e8).expect("100 MHz point");
    let m = 10f64.powf(s.mag_db[k] / 20.0);
    let ph = s.phase_deg[k].to_radians();
    let got = C64::new(m * ph.cos(), m * ph.sin());
    let want = C64::new(2.937021e-3, -4.971716e-6);
    assert!(rel(got, want) < 1e-4, "AC V(p3) at 100 MHz: {got:?} vs dense {want:?}");
    // Noise at output p1: dense onoise_total = 4.237816e-6 V rms; the stale order gives infinity, and its 100 MHz
    // density is 0.6 % low.
    let o = analysis::SimOptions::for_circuit(&c);
    let n = noise::noise(&c, "p1", "V1", 1.0, 1e9, 5, &o).expect("noise");
    let kn = n.f.iter().position(|&f| f == 1e8).expect("100 MHz point");
    assert!((n.onoise[kn] / 1.287724e-10 - 1.0).abs() < 1e-4, "noise at 100 MHz: {:.6e}", n.onoise[kn]);
    assert!((n.onoise_total / 4.237816e-6 - 1.0).abs() < 1e-3, "total output noise: {:.6e}", n.onoise_total);
}

#[test]
fn transient_reaches_the_stale_order_in_the_engine() {
    // A 1 V pulse into the cable (rise 10 ns, 200 us window, adaptive step): the order taken at the operating point
    // is stale for the companion matrix. Dense LU peaks: |V(p3)| 2.105 V, |V(R4_1)| 0.285 V, |V(p0)| 1.010 V; the
    // stale order rings to 77 V / 6441 V / 0.12 V... and takes 6866 steps instead of 1882.
    let c = xfmr_cable(true);
    let w = analysis::tran(&c, 2e-4, 0.0).expect("tran");
    assert!(w.t.len() > 500, "a real transient: {} points", w.t.len());
    let peak = |name: &str| v_series(&w, name).iter().fold(0.0f64, |m, &v| m.max(v.abs()));
    let (p3, r41, p0) = (peak("V(p3)"), peak("V(R4_1)"), peak("V(p0)"));
    assert!((p3 - 2.1048).abs() < 0.1, "peak |V(p3)| {p3:.4} V, dense 2.1048 V");
    assert!((r41 - 0.2854).abs() < 0.05, "peak |V(R4_1)| {r41:.4} V, dense 0.2854 V");
    assert!((p0 - 1.0104).abs() < 0.05, "peak |V(p0)| {p0:.4} V, dense 1.0104 V");
    // a passive network driven by 1 V peaks below 5 V everywhere on these nets (the stale order did not)
    for name in ["V(p3)", "V(p4)", "V(R4_1)", "V(L5_1)"] {
        assert!(peak(name) < 5.0, "{name} peak {:.3} V", peak(name));
    }
}
