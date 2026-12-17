//! `tline` (A+, A-, B+, B-) and `tline_diff` (A1, A2, B1, B2, refA, refB):
//! transmission lines with controlled impedance (DEVICES_EXT.md B16).
//!
//! # Transient model
//!
//! A lossless section is the exact Branin / method-of-characteristics model
//! (the same equations as ngspice's `T` element):
//!
//! ```text
//! v1(t) - Z0 i1(t) = v2(t - Td) + Z0 i2(t - Td)
//! v2(t) - Z0 i2(t) = v1(t - Td) + Z0 i1(t - Td)
//! ```
//!
//! with two branch-current unknowns per section, so every stamp is constant
//! (the device is linear and the LU is reused). The incoming waves come from a
//! history of accepted points, linearly interpolated at t - Td. A slope change
//! of an outgoing wave (a source corner, an arriving reflection) schedules a
//! breakpoint one delay later, so edges land on time points and are not
//! smeared; the step is limited to the section delay.
//!
//! Losses: the line is cut into N lossless sections (N from the attenuation at
//! `floss`, 1 for a low-loss line, up to 16; `nseg` overrides) with the series
//! resistance and the shunt conductance lumped between them (half segments at
//! both ends). For a constant R and G (electrical mode `r`, `g`) this is the
//! classic lumped-loss approximation of LTRA (first-order exact in R/Z0 per
//! section). Geometry mode adds two one-pole cells fitted at `floss` (default
//! 100 MHz): conductor loss Rdc + (Rx || Lx) with Rx = R_skin(floss) / 0.9 and
//! the corner at floss / 3 (DC resistance exact, R(floss) exact), dielectric
//! loss as a series Rd-Cd shunt with the same corner (no DC leakage). The
//! reference conductors A- and B- are tied by `rref` (default 1 mΩ; 0 =
//! isolated ports as in SPICE).
//!
//! DC: v1 = v2 (+ loop resistance), i1 = -i2 per section. `ltra_dc = 1` selects the DC equations of SPICE's
//! `O`/`LTRA` element instead (what the magnetics family maps `O` cards to): a series resistance `r len` from A+
//! to B+ only, and a current-controlled current source carrying that current into B- and out of A- (ngspice's
//! LTRA treats the reference conductor as an ideal current source, so its two pins alone have no voltage
//! relation). A 2-wire loop (A+ driven, A- grounded, B+ loaded to B-) behaves as the 2-port DC model in both; the
//! two models differ only on isolated / open reference pins. The ladder's internal nodes and branch currents are
//! held at their DC steady state for the O model's current, so a transient after a DC operating point starts
//! settled. `ltra_dc = 1` is accepted on the ideal variant with `r` set, `g = 0`, `rref = 0` (a constant-R line).
//!
//! AC: the exact frequency-domain two-port of the uniform line,
//! `(v1 - P v2) / Zc = i1 + P i2` with P = exp(-gamma l),
//! gamma = sqrt((R + jwL)(G + jwC)), Zc = sqrt((R + jwL)/(G + jwC)), with the
//! skin-effect R(f) and dielectric G(f) of the geometry (`Device::ac_load`).
//!
//! `tline_diff` is the same model per propagation mode: even (Ve = (V1+V2)/2,
//! Ie = (I1+I2)/2, impedance Z0e) and odd (Vo = (V1-V2)/2, Io = (I1-I2)/2,
//! impedance Z0o), each with its own delay, so Zdiff = 2 Z0o and
//! Zcm = Z0e / 2 and unequal terminations convert modes. Conductor DC
//! resistance is lumped at both ends (half each); the AC model uses the exact
//! lossy modes.

use std::collections::VecDeque;

/// Delays below this (1 ps, about 0.2 mm of line) do not limit the time step or schedule breakpoints: such a line
/// (or a typo like len = 1e-300) acts as the wire it is; steps longer than the delay interpolate implicitly.
const TD_WIRE: f64 = 1e-12;

use super::common::*;
use super::tline_geom::{cexp, resolve, Line, Mode};
use crate::checks::DcInfo;
use crate::circuit::Part;
use crate::device::Device;
use crate::diag::Diag;
use crate::engine::{AcceptCtx, LoadCtx, Setup, States};
use crate::num::C64;

pub fn owns(kind: &str) -> bool {
    matches!(kind, "tline" | "tline_diff")
}

pub fn pin_names(kind: &str, _variant: Option<&str>) -> Option<&'static [&'static str]> {
    match kind {
        "tline" => Some(&["A+", "A-", "B+", "B-"]),
        "tline_diff" => Some(&["A1", "A2", "B1", "B2", "refA", "refB"]),
        _ => None,
    }
}

pub fn pin_counts(kind: &str, _variant: Option<&str>) -> Option<&'static [usize]> {
    match kind {
        "tline" => Some(&[4]),
        "tline_diff" => Some(&[6]),
        _ => None,
    }
}

pub fn specs(kind: &str) -> Option<Vec<Spec>> {
    if !owns(kind) {
        return None;
    }
    Some(vec![
        gt0("len"),
        gt0("z0"),
        gt0("z0o"),
        gt0("z0e"),
        ge0("td"),
        range("vf", 1e-3, 1.0),
        range("vfo", 1e-3, 1.0),
        range("vfe", 1e-3, 1.0),
        ge0("r"),
        ge0("g"),
        gt0("w"),
        gt0("mm2"),
        gt0("h"),
        gt0("s"),
        ge0("t"),
        ge0("oz"),
        range("er", 1.0, 300.0),
        range("ereff", 0.0, 300.0),
        range("tand", 0.0, 1.0),
        gt0("d"),
        range("awg", -3.0, 60.0),
        ge0("ins"),
        gt0("dout"),
        ge0("tsh"),
        ge0("twist"),
        gt0("floss"),
        gt0("rho"),
        range("nseg", 0.0, 64.0),
        ge0("rref"),
        range("ltra_dc", 0.0, 1.0),
    ])
}

fn line_of(p: &Part) -> Result<Line, Diag> {
    // geometry values at the edge of double precision (h = 1e308, w = 1e-308) give a NaN / infinite
    // impedance or delay; the history buffer then indexes with a NaN time
    let finite = |m: &Mode| {
        m.z0.is_finite() && m.z0 > 0.0 && m.v.is_finite() && m.v > 0.0 && [m.rdc, m.ks, m.r0, m.g0].iter().all(|x| x.is_finite())
    };
    let r = resolve(p.kind == "tline_diff", p.variant.as_deref(), &p.p).and_then(|l| {
        let td = l.len / l.m.v;
        if finite(&l.m) && l.even.as_ref().is_none_or(finite) && l.len.is_finite() && td.is_finite() && td > 0.0 {
            Ok(l)
        } else {
            Err("the geometry gives no finite impedance and delay (a dimension near 1e308 or 1e-308)".to_string())
        }
    });
    let r = r.and_then(|l| {
        // the SPICE O/LTRA DC model is a constant series resistance between A+ and B+ and an ideal return current
        // source: no shunt, skin or dielectric cells, and no rref tie (the reference pins are the current source's)
        let ltra_dc = p.num("ltra_dc", 0.0) >= 0.5;
        if ltra_dc {
            let electrical = p.kind == "tline" && p.variant.as_deref().is_none_or(|v| v == "ideal");
            let constant_r = l.m.rdc == 0.0 && l.m.ks == 0.0 && l.m.tan == 0.0 && l.m.g0 == 0.0;
            if !(electrical && constant_r && p.num("rref", 1e-3) == 0.0) {
                return Err("ltra_dc = 1 needs the ideal variant, g = 0 and rref = 0".to_string());
            }
        }
        Ok(l)
    });
    r.map_err(|e| {
        param_err(
            p,
            "",
            format!("{} ({} {}): {}.", p.id, p.kind, p.variant.as_deref().unwrap_or("ideal"), e),
            format!("Fix the {} parameters (see DEVICES_EXT.md B16).", p.id),
        )
    })
}

pub fn check_part(p: &Part, out: &mut Vec<Diag>) {
    if let Err(d) = line_of(p) {
        out.push(d);
    }
}

pub fn dc_info(p: &Part) -> DcInfo {
    let ltra_dc = p.num("ltra_dc", 0.0) >= 0.5;
    let tie = p.num("rref", 1e-3) > 0.0 && !ltra_dc;
    let mut groups = if p.kind == "tline" { vec![vec![0, 2]] } else { vec![vec![0, 2], vec![1, 3]] };
    if tie {
        groups.push(if p.kind == "tline" { vec![1, 3] } else { vec![4, 5] });
    }
    // a lossless line between grounded references is a DC short of A+ to B+; with ltra_dc = 1 the line is a series
    // resistance from A+ to B+ at DC whatever the reference nets are (a short when r = 0), and the reference pins
    // carry the return current as an ideal current source (no DC path of their own)
    let mut vbranches = vec![];
    if p.kind == "tline" && p.nets.len() == 4 {
        if let Ok(l) = resolve(false, p.variant.as_deref(), &p.p) {
            let r = l.m.rdc + l.m.r0;
            if ltra_dc {
                if r == 0.0 {
                    vbranches.push((0, 2));
                }
            } else if p.nets[1] == p.nets[3] && r == 0.0 {
                vbranches.push((0, 2));
            }
        }
    }
    DcInfo { groups, vbranches, ibranches: vec![], optional: vec![] }
}

pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
    let ln = line_of(p)?;
    if p.kind == "tline_diff" {
        Ok(Box::new(TLineDiff::new(p, ln)))
    } else {
        Ok(Box::new(TLine::new(p, ln)))
    }
}

// ------------------------------------------------------------------ history

/// Accepted outgoing waves of a delay section (two ports) and the breakpoints
/// they schedule.
#[derive(Clone, Debug, Default)]
pub struct Hist {
    pub td: f64,
    buf: VecDeque<(f64, [f64; 2])>,
    bps: VecDeque<f64>,
    /// Delay of the whole line (activity scale).
    scale: f64,
    /// Last accepted time at which a wave changed noticeably within one line delay.
    t_active: f64,
}

const MAX_BPS: usize = 20_000;

impl Hist {
    fn new(td: f64, scale: f64) -> Hist {
        Hist { td, buf: VecDeque::new(), bps: VecDeque::new(), scale, t_active: f64::NEG_INFINITY }
    }
    /// Last accepted point (for steps longer than the delay).
    fn tail(&self) -> Option<(f64, [f64; 2])> {
        self.buf.back().copied()
    }
    /// Waves are travelling: some changed noticeably within the last few line delays.
    fn active(&self, t: f64) -> bool {
        // a delay under TD_WIRE (about 0.2 mm of line) is a wire: it never holds the step down
        self.td >= TD_WIRE && t - self.t_active < 4.0 * self.scale
    }
    fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }
    fn seed(&mut self, t: f64, w: [f64; 2]) {
        self.buf.clear();
        self.bps.clear();
        self.buf.push_back((t, w));
        self.t_active = f64::NEG_INFINITY;
    }
    /// Waves at time t (linear interpolation; constant before the first point).
    fn at(&self, t: f64) -> [f64; 2] {
        let n = self.buf.len();
        if n == 0 {
            return [0.0; 2];
        }
        if t <= self.buf[0].0 {
            return self.buf[0].1;
        }
        if t >= self.buf[n - 1].0 {
            return self.buf[n - 1].1;
        }
        let j = self.buf.partition_point(|e| e.0 <= t);
        let (t0, w0) = self.buf[j - 1];
        let (t1, w1) = self.buf[j];
        let a = (t - t0) / (t1 - t0);
        [w0[0] + a * (w1[0] - w0[0]), w0[1] + a * (w1[1] - w0[1])]
    }
    fn push(&mut self, t: f64, w: [f64; 2]) {
        if let Some(last) = self.buf.back_mut() {
            if t <= last.0 {
                *last = (last.0, w);
                return;
            }
        }
        self.buf.push_back((t, w));
        let n = self.buf.len();
        if n >= 2 {
            // activity: the change over one line delay at the present rate is above 0.1 %
            let (t1, w1) = self.buf[n - 2];
            if (0..2).any(|k| (w[k] - w1[k]).abs() / (t - t1) * self.scale > 1e-3 * (w[k].abs().max(w1[k].abs()) + 1e-3)) {
                self.t_active = t;
            }
        }
        if n >= 3 {
            let (t0, w0) = self.buf[n - 3];
            let (t1, w1) = self.buf[n - 2];
            let (t2, w2) = self.buf[n - 1];
            // a corner: the slope changes by more than 20 % and the kink is visible over the longer
            // of the two steps (the step right after a breakpoint is tiny)
            let hmax = (t2 - t1).max(t1 - t0);
            let corner = (0..2).any(|k| {
                let s1 = (w1[k] - w0[k]) / (t1 - t0);
                let s2 = (w2[k] - w1[k]) / (t2 - t1);
                let ds = (s2 - s1).abs();
                let mag = w0[k].abs().max(w1[k].abs()).max(w2[k].abs());
                ds > 0.2 * s1.abs().max(s2.abs()) && ds * hmax > 1e-4 * mag + 1e-6
            });
            let bp = t1 + self.td;
            if corner && self.td >= TD_WIRE && bp > t2 * (1.0 + 1e-12) + 1e-18 && self.bps.len() < MAX_BPS && self.bps.back().is_none_or(|&b| bp > b) {
                self.bps.push_back(bp);
            }
        }
        // queries from now on are at t' - td with t' > t
        let tq = t - self.td;
        while self.buf.len() > 3 && self.buf[1].0 <= tq {
            self.buf.pop_front();
        }
        while self.bps.front().is_some_and(|&b| b <= t) {
            self.bps.pop_front();
        }
    }
    fn next_bp(&self, t: f64) -> f64 {
        self.bps.iter().copied().find(|&b| b > t).unwrap_or(f64::INFINITY)
    }
}

// ------------------------------------------------------------------ stamps

/// A matrix entry with its constant and ag0-proportional coefficients.
#[derive(Clone, Copy, Debug)]
struct St {
    h: usize,
    s: f64,
    d: f64,
}

/// Subtract a transient stamp list from the AC matrix.
fn unstamp(list: &[St], w: f64, m: &mut [C64]) {
    for e in list {
        m[e.h] -= C64::new(e.s, w * e.d);
    }
}

// ------------------------------------------------------------------ tline

#[derive(Clone, Copy, Debug)]
enum El {
    Res { a: usize, b: usize, g: f64 },
    Ind { a: usize, b: usize, l: f64, br: usize, st: usize },
    Cap { a: usize, b: usize, c: f64, st: usize },
}

#[derive(Clone, Debug)]
struct Sec {
    p1: usize,
    r1: usize,
    p2: usize,
    r2: usize,
    /// Local branch indices (into `TLine::brs`).
    b1: usize,
    b2: usize,
    hist: Hist,
    /// Handles: tran rows, dc rows.
    tran: Vec<St>,
    dc: Vec<St>,
    /// Steps longer than the delay: (b1,p2), (b1,r2), (b1,b2), (b2,p1), (b2,r1), (b2,b1).
    imp: [usize; 6],
}

pub struct TLine {
    pins: [usize; 4],
    ln: Line,
    z0: f64,
    rref: f64,
    /// Local node -> unknown (0..4 are the pins).
    nodes: Vec<usize>,
    /// Local branch -> unknown.
    brs: Vec<usize>,
    els: Vec<El>,
    secs: Vec<Sec>,
    /// Constant + dynamic stamps of the elements (not the sections), and their handles.
    el_st: Vec<St>,
    /// Exact AC: handles of the port rows and KCL entries, and the internal diagonals.
    ac_h: [usize; 16],
    ac_diag: Vec<usize>,
    tie_h: [usize; 4],
    /// `ltra_dc`: the DC equations follow SPICE's O/LTRA element, not the line's own 2-port DC limit.
    ltra_dc: bool,
    /// The LTRA DC stamps and the branch unknown that carries its line current.
    dc_st: Vec<St>,
    dc_bi: usize,
    /// The last load was the LTRA DC model (its pin currents come from `dc_bi`, not from the ladder).
    dc_active: bool,
}

impl TLine {
    fn new(p: &Part, ln: Line) -> TLine {
        let pins = [p.nets[0], p.nets[1], p.nets[2], p.nets[3]];
        let m = ln.m;
        let len = ln.len;
        // lumped-loss error ~ (alpha l) / N: one section per 0.0125 Np keeps it near 0.3 % of the step
        let n_auto = if m.lossless() { 1 } else { ((m.alpha(ln.floss) * len / 0.0125).ceil() as usize).clamp(1, 16) };
        let nseg = match p.num("nseg", 0.0).round() as i64 {
            k if k >= 1 => (k as usize).min(64),
            _ => n_auto,
        };
        let mut t = TLine {
            pins,
            z0: m.z0,
            rref: p.num("rref", 1e-3).max(0.0),
            ln,
            nodes: vec![0; 4],
            brs: vec![],
            els: vec![],
            secs: vec![],
            el_st: vec![],
            ac_h: [0; 16],
            ac_diag: vec![],
            tie_h: [0; 4],
            ltra_dc: p.num("ltra_dc", 0.0) >= 0.5,
            dc_st: vec![],
            dc_bi: usize::MAX,
            dc_active: false,
        };
        t.topology(nseg);
        t
    }

    fn node(&mut self) -> usize {
        self.nodes.push(0);
        self.nodes.len() - 1
    }
    fn branch(&mut self) -> usize {
        self.brs.push(0);
        self.brs.len() - 1
    }

    /// Series block from a to `b` (or a new node), fraction f of the whole line: returns the far node.
    fn series(&mut self, a: usize, f: f64, b: Option<usize>) -> usize {
        let m = self.ln.m;
        let (rdc, rx, lx) = self.series_vals(&m);
        let f = f * self.ln.len;
        let r = rdc * f;
        let end = b.unwrap_or_else(|| self.node());
        if rx > 0.0 {
            let mid = if r > 0.0 {
                let mid = self.node();
                self.els.push(El::Res { a, b: mid, g: 1.0 / r });
                mid
            } else {
                a
            };
            self.els.push(El::Res { a: mid, b: end, g: 1.0 / (rx * f) });
            let br = self.branch();
            self.els.push(El::Ind { a: mid, b: end, l: lx * f, br, st: 0 });
        } else if r > 0.0 {
            self.els.push(El::Res { a, b: end, g: 1.0 / r });
        }
        end
    }

    /// (Rdc + r, Rx cell, Lx cell) per metre for the series blocks.
    fn series_vals(&self, m: &Mode) -> (f64, f64, f64) {
        let rdc = m.rdc + m.r0;
        if m.ks > 0.0 {
            let f = self.ln.floss;
            let rs = (m.rdc * m.rdc + m.ks * m.ks * f).sqrt() - m.rdc;
            let rx = rs / 0.9;
            let lx = rx / (2.0 * std::f64::consts::PI * f / 3.0);
            (rdc, rx, lx)
        } else {
            (rdc, 0.0, 0.0)
        }
    }

    fn has_series(&self) -> bool {
        let m = self.ln.m;
        m.rdc + m.r0 > 0.0 || m.ks > 0.0
    }

    /// Shunt block at node n against reference node r (fraction f).
    fn shunt(&mut self, n: usize, r: usize, f: f64) {
        let m = self.ln.m;
        let f = f * self.ln.len;
        if m.g0 > 0.0 {
            self.els.push(El::Res { a: n, b: r, g: m.g0 * f });
        }
        if m.tan > 0.0 {
            let w = 2.0 * std::f64::consts::PI * self.ln.floss;
            let gc = w * m.c() * m.tan / 0.9;
            let cd = gc / (w / 3.0);
            let k = self.node();
            self.els.push(El::Res { a: n, b: k, g: gc * f });
            self.els.push(El::Cap { a: k, b: r, c: cd * f, st: 0 });
        }
    }

    fn topology(&mut self, n: usize) {
        let (ap, am, bp, bm) = (0usize, 1usize, 2usize, 3usize);
        let ser = self.has_series();
        let shunt = self.ln.m.g0 > 0.0 || self.ln.m.tan > 0.0;
        let f = 1.0 / n as f64;
        let td = self.ln.len / self.ln.m.v / n as f64;
        let mut cur = if ser { self.series(ap, 0.5 * f, None) } else { ap };
        for k in 0..n {
            let last = k + 1 == n;
            let p1 = cur;
            if shunt {
                self.shunt(p1, am, 0.5 * f);
            }
            let r2 = if last { bm } else { am };
            let p2 = if last && !ser { bp } else { self.node() };
            let (b1, b2) = (self.branch(), self.branch());
            self.secs.push(Sec { p1, r1: am, p2, r2, b1, b2, hist: Hist::new(td, td * n as f64), tran: vec![], dc: vec![], imp: [0; 6] });
            if shunt {
                self.shunt(p2, r2, 0.5 * f);
            }
            cur = if last {
                if ser {
                    self.series(p2, 0.5 * f, Some(bp));
                }
                bp
            } else if ser {
                self.series(p2, f, None)
            } else {
                p2
            };
        }
        let _ = cur;
    }

    fn u(&self, local: usize) -> usize {
        self.nodes[local]
    }

    fn waves(&self, s: &Sec, x: &[f64]) -> [f64; 2] {
        let v1 = x[self.u(s.p1)] - x[self.u(s.r1)];
        let v2 = x[self.u(s.p2)] - x[self.u(s.r2)];
        let i1 = x[self.brs[s.b1]];
        let i2 = x[self.brs[s.b2]];
        [v1 + self.z0 * i1, v2 + self.z0 * i2]
    }

    /// The SPICE `O`/LTRA DC equations (`ltra_dc = 1`): a branch current `i` through the series resistance
    /// `r len` from A+ to B+ (a short when it is 0), the same current entering B- and leaving A- (ngspice's LTRA
    /// carries the return current with an ideal current source), and the ladder's internal nodes and branch
    /// currents at its DC steady state for that current (the voltage drops of a wire of resistance `r len`), so a
    /// transient after the operating point starts settled.
    fn dc_model(&mut self, s: &mut Setup) {
        let (ap, am, bp, bm) = (self.pins[0], self.pins[1], self.pins[2], self.pins[3]);
        let n = self.secs.len();
        let rtot = self.ln.m.r0 * self.ln.len;
        let bi = self.brs[0];
        let mut st: Vec<St> = vec![];
        let mut push = |r: usize, c: usize, v: f64| st.push(St { h: s.entry(r, c), s: v, d: 0.0 });
        // branch row: v(A+) - v(B+) - R i = 0
        push(bi, ap, 1.0);
        push(bi, bp, -1.0);
        push(bi, bi, -rtot);
        // KCL: i into A+ and B-, out of B+ and A-
        push(ap, bi, 1.0);
        push(bp, bi, -1.0);
        push(bm, bi, 1.0);
        push(am, bi, -1.0);
        // section branch currents: i1 = i, i2 = -i (the first i1 is `bi` itself)
        for k in 0..n {
            let (b1, b2) = (self.brs[2 * k], self.brs[2 * k + 1]);
            if k > 0 {
                push(b1, b1, 1.0);
                push(b1, bi, -1.0);
            }
            push(b2, b2, 1.0);
            push(b2, bi, 1.0);
        }
        if rtot == 0.0 {
            // no series element: the ladder has no internal node at n = 1 (with nseg > 1 its nodes are all at v(A+))
            for k in 4..self.nodes.len() {
                let p = self.nodes[k];
                push(p, p, 1.0);
                push(p, ap, -1.0);
            }
        } else {
            for k in 0..n {
                let p1 = self.nodes[4 + 2 * k];
                let p2 = self.nodes[4 + 2 * k + 1];
                // the ladder's DC steady state: section k sits at ((k + 0.5) / n) R from A+; its last port is
                // referred to B- (r1 = A-, r2 = B-), the others to A-
                let c = ((k as f64 + 0.5) / n as f64) * rtot;
                for p in [p1, p2] {
                    push(p, p, 1.0);
                    push(p, ap, -1.0);
                    push(p, bi, c);
                }
                if k + 1 == n {
                    push(p2, bm, -1.0);
                    push(p2, am, 1.0);
                }
            }
        }
        self.dc_st = st;
        self.dc_bi = bi;
    }
}

fn add(list: &mut Vec<St>, s: &mut Setup, r: usize, c: usize, v: f64) {
    if v != 0.0 {
        list.push(St { h: s.entry(r, c), s: v, d: 0.0 });
    } else {
        s.entry(r, c);
    }
}

impl Device for TLine {
    fn setup(&mut self, s: &mut Setup) {
        for k in 0..4 {
            self.nodes[k] = self.pins[k];
        }
        for k in 4..self.nodes.len() {
            self.nodes[k] = s.internal(&format!("n{}", k - 4));
        }
        for k in 0..self.brs.len() {
            self.brs[k] = s.branch(&format!("line {}", k));
        }
        // elements
        let mut st = Vec::new();
        for e in self.els.iter_mut() {
            match e {
                El::Res { a, b, g } => {
                    let (a, b) = (self.nodes[*a], self.nodes[*b]);
                    for (r, c, v) in [(a, a, *g), (b, b, *g), (a, b, -*g), (b, a, -*g)] {
                        st.push(St { h: s.entry(r, c), s: v, d: 0.0 });
                    }
                }
                El::Ind { a, b, l, br, st: stx } => {
                    let (a, b, j) = (self.nodes[*a], self.nodes[*b], self.brs[*br]);
                    for (r, c, v) in [(a, j, 1.0), (b, j, -1.0), (j, a, 1.0), (j, b, -1.0)] {
                        st.push(St { h: s.entry(r, c), s: v, d: 0.0 });
                    }
                    st.push(St { h: s.entry(j, j), s: 0.0, d: -*l });
                    *stx = s.state_flux();
                }
                El::Cap { a, b, c, st: stx } => {
                    let (a, b) = (self.nodes[*a], self.nodes[*b]);
                    for (r, cc, v) in [(a, a, *c), (b, b, *c), (a, b, -*c), (b, a, -*c)] {
                        st.push(St { h: s.entry(r, cc), s: 0.0, d: v });
                    }
                    *stx = s.state_charge();
                }
            }
        }
        self.el_st = st;
        // sections
        let z0 = self.z0;
        let nodes = self.nodes.clone();
        let brs = self.brs.clone();
        for sec in self.secs.iter_mut() {
            let (p1, r1, p2, r2) = (nodes[sec.p1], nodes[sec.r1], nodes[sec.p2], nodes[sec.r2]);
            let (b1, b2) = (brs[sec.b1], brs[sec.b2]);
            let mut tr = Vec::new();
            let mut dc = Vec::new();
            // KCL (both modes)
            for (r, c, v) in [(p1, b1, 1.0), (r1, b1, -1.0), (p2, b2, 1.0), (r2, b2, -1.0)] {
                add(&mut tr, s, r, c, v);
                add(&mut dc, s, r, c, v);
            }
            // transient rows: v1 - z0 i1 = E1, v2 - z0 i2 = E2
            for (r, c, v) in [(b1, p1, 1.0), (b1, r1, -1.0), (b1, b1, -z0), (b2, p2, 1.0), (b2, r2, -1.0), (b2, b2, -z0)] {
                add(&mut tr, s, r, c, v);
            }
            // dc rows: v1 - v2 = 0, i1 + i2 = 0
            for (r, c, v) in [(b1, p1, 1.0), (b1, r1, -1.0), (b1, p2, -1.0), (b1, r2, 1.0), (b2, b1, 1.0), (b2, b2, 1.0)] {
                add(&mut dc, s, r, c, v);
            }
            sec.tran = tr;
            sec.dc = dc;
            sec.imp = [s.entry(b1, p2), s.entry(b1, r2), s.entry(b1, b2), s.entry(b2, p1), s.entry(b2, r1), s.entry(b2, b1)];
        }
        // exact AC two-port on the first section's b1 (port A) and the last section's b2 (port B)
        let ba = brs[self.secs[0].b1];
        let bb = brs[self.secs[self.secs.len() - 1].b2];
        let [ap, am, bp, bm] = self.pins;
        let ent = [
            (ba, ap),
            (ba, am),
            (ba, bp),
            (ba, bm),
            (ba, ba),
            (ba, bb),
            (bb, bp),
            (bb, bm),
            (bb, ap),
            (bb, am),
            (bb, bb),
            (bb, ba),
            (ap, ba),
            (am, ba),
            (bp, bb),
            (bm, bb),
        ];
        for (k, (r, c)) in ent.iter().enumerate() {
            self.ac_h[k] = s.entry(*r, *c);
        }
        self.ac_diag.clear();
        for k in 4..self.nodes.len() {
            self.ac_diag.push(s.entry(self.nodes[k], self.nodes[k]));
        }
        for &b in &self.brs {
            if b != ba && b != bb {
                self.ac_diag.push(s.entry(b, b));
            }
        }
        self.tie_h = [s.entry(am, am), s.entry(bm, bm), s.entry(am, bm), s.entry(bm, am)];
        if self.ltra_dc {
            self.dc_model(s);
        }
    }

    fn load(&mut self, cx: &mut LoadCtx) {
        let dc = cx.dc();
        self.dc_active = dc && self.ltra_dc;
        // (ltra_dc's DC is stamped by dc_model, which never ties the reference pins)
        // seed the history from the first DC load (Live::edit starts with one)
        if dc && self.secs[0].hist.is_empty() {
            for k in 0..self.secs.len() {
                let w = self.waves(&self.secs[k], cx.x);
                self.secs[k].hist.seed(cx.t, w);
            }
        }
        if self.dc_active {
            for e in &self.dc_st {
                cx.m[e.h] += e.s;
            }
            return;
        }
        for e in &self.el_st {
            cx.m[e.h] += e.s + cx.ag0 * e.d;
        }
        for e in &self.els {
            match *e {
                El::Ind { l, br, st, .. } => {
                    let j = self.brs[br];
                    let i = cx.x[j];
                    let (cq, ag0) = cx.integrate(st, l * i);
                    cx.rhs[j] += cq - ag0 * l * i;
                }
                El::Cap { a, b, c, st } => {
                    let (a, b) = (self.nodes[a], self.nodes[b]);
                    let v = cx.x[a] - cx.x[b];
                    let (cq, ag0) = cx.integrate(st, c * v);
                    let ieq = cq - ag0 * c * v;
                    cx.rhs[a] -= ieq;
                    cx.rhs[b] += ieq;
                }
                El::Res { .. } => {}
            }
        }
        if self.rref > 0.0 && !self.ltra_dc {
            let g = 1.0 / self.rref;
            cx.m[self.tie_h[0]] += g;
            cx.m[self.tie_h[1]] += g;
            cx.m[self.tie_h[2]] -= g;
            cx.m[self.tie_h[3]] -= g;
        }
        for sec in &self.secs {
            let list = if dc { &sec.dc } else { &sec.tran };
            for e in list {
                cx.m[e.h] += e.s;
            }
            if !dc {
                let tq = cx.t - sec.hist.td;
                match sec.hist.tail() {
                    // step longer than the delay (an idle line, see step_limit): the delayed
                    // wave lies inside this step, interpolate towards the unknown present one
                    Some((tl, wl)) if tq > tl && cx.t > tl => {
                        let a = ((tq - tl) / (cx.t - tl)).clamp(0.0, 1.0);
                        cx.rhs[self.brs[sec.b1]] += (1.0 - a) * wl[1];
                        cx.rhs[self.brs[sec.b2]] += (1.0 - a) * wl[0];
                        let z = self.z0;
                        for (k, v) in [-a, a, -a * z, -a, a, -a * z].into_iter().enumerate() {
                            cx.m[sec.imp[k]] += v;
                        }
                    }
                    _ => {
                        let w = sec.hist.at(tq);
                        // E1 = w2(t - td), E2 = w1(t - td)
                        cx.rhs[self.brs[sec.b1]] += w[1];
                        cx.rhs[self.brs[sec.b2]] += w[0];
                    }
                }
            }
        }
    }

    fn accept(&mut self, a: &AcceptCtx) -> bool {
        for k in 0..self.secs.len() {
            let w = self.waves(&self.secs[k], a.x);
            if a.dc {
                self.secs[k].hist.seed(a.t, w);
            } else {
                self.secs[k].hist.push(a.t, w);
            }
        }
        false
    }

    fn has_breakpoints(&self) -> bool {
        true
    }

    fn next_breakpoint(&self, t: f64) -> f64 {
        self.secs.iter().map(|s| s.hist.next_bp(t)).fold(f64::INFINITY, f64::min)
    }

    fn has_step_limit(&self) -> bool {
        true
    }

    /// The section delay while waves travel; an idle line lets the step grow (steps longer
    /// than the delay interpolate implicitly, the line then acts as the wire it is at DC).
    fn step_limit(&self, t: f64) -> f64 {
        if self.secs.iter().any(|s| s.hist.active(t)) {
            self.secs[0].hist.td.max(TD_WIRE)
        } else {
            f64::INFINITY
        }
    }

    fn pin_currents(&self, x: &[f64], st: &States, out: &mut [f64]) {
        for o in out.iter_mut() {
            *o = 0.0;
        }
        if self.dc_active {
            // SPICE O/LTRA DC: i enters A+ and B- and leaves B+ and A- (the reference pins carry the return current)
            let i = x[self.dc_bi];
            out[0] = i;
            out[1] = -i;
            out[2] = -i;
            out[3] = i;
            return;
        }
        let mut add = |local: usize, i: f64| {
            if local < 4 {
                out[local] += i;
            }
        };
        for e in &self.els {
            match *e {
                El::Res { a, b, g } => {
                    let i = g * (x[self.nodes[a]] - x[self.nodes[b]]);
                    add(a, i);
                    add(b, -i);
                }
                El::Ind { a, b, br, .. } => {
                    let i = x[self.brs[br]];
                    add(a, i);
                    add(b, -i);
                }
                El::Cap { a, b, st: s, .. } => {
                    let i = st.cq(s);
                    add(a, i);
                    add(b, -i);
                }
            }
        }
        for s in &self.secs {
            let (i1, i2) = (x[self.brs[s.b1]], x[self.brs[s.b2]]);
            add(s.p1, i1);
            add(s.r1, -i1);
            add(s.p2, i2);
            add(s.r2, -i2);
        }
        if self.rref > 0.0 {
            let i = (x[self.pins[1]] - x[self.pins[3]]) / self.rref;
            add(1, i);
            add(3, -i);
        }
    }

    fn ac_load(&self, w: f64, m: &mut [C64]) {
        // remove the transient (G + jwC) contribution of the whole ladder ...
        unstamp(&self.el_st, w, m);
        for s in &self.secs {
            unstamp(&s.tran, w, m);
        }
        // ... park the internal unknowns ...
        for &h in &self.ac_diag {
            m[h] += C64::new(1.0, 0.0);
        }
        // ... and stamp the exact two-port: (v1 - P v2)/Zc - i1 - P i2 = 0 (and swapped)
        let (g, zc) = self.ln.m.gamma_zc(w);
        let p = cexp(C64::new(-g.re * self.ln.len, -g.im * self.ln.len));
        let y = C64::new(1.0, 0.0) / zc;
        let py = p * y;
        let one = C64::new(1.0, 0.0);
        let h = &self.ac_h;
        let vals = [y, -y, -py, py, -one, -p, y, -y, -py, py, -one, -p, one, -one, one, -one];
        for k in 0..16 {
            m[h[k]] += vals[k];
        }
    }

    fn take_state(&mut self) -> Option<Box<dyn std::any::Any>> {
        let v: Vec<Hist> = self.secs.iter().map(|s| s.hist.clone()).collect();
        Some(Box::new(v))
    }

    fn give_state(&mut self, s: Box<dyn std::any::Any>) {
        if let Ok(v) = s.downcast::<Vec<Hist>>() {
            if v.len() == self.secs.len() {
                for (sec, h) in self.secs.iter_mut().zip(v.iter()) {
                    let td = sec.hist.td;
                    sec.hist = h.clone();
                    sec.hist.td = td;
                }
            }
        }
    }
}

// ------------------------------------------------------------------ tline_diff

/// Coupled pair by modal decomposition. Branch unknowns: I1A, I2A, I1B, I2B
/// (currents into A1, A2, B1, B2, returning through refA / refB). Their rows
/// hold the even-A, odd-A, even-B, odd-B mode equations.
pub struct TLineDiff {
    pins: [usize; 6],
    ln: Line,
    even: Mode,
    /// Lumped conductor resistance at each end, per conductor (Ω).
    r: f64,
    rref: f64,
    br: [usize; 4],
    /// [even, odd]
    hist: [Hist; 2],
    tran: Vec<St>,
    dc: Vec<St>,
    /// AC entries: rows (4 branches) x columns (6 pins + 4 branches).
    ac_h: Vec<usize>,
    tie_h: [usize; 4],
}

/// Modal coefficient vectors over (A1, A2, B1, B2, refA, refB) for the voltage and over
/// (I1A, I2A, I1B, I2B) for the current of mode `m` (0 even, 1 odd) at end `e` (0 A, 1 B).
fn modal(m: usize, e: usize) -> ([f64; 6], [f64; 4]) {
    let sgn = if m == 0 { 1.0 } else { -1.0 };
    let mut v = [0.0; 6];
    let mut i = [0.0; 4];
    v[2 * e] = 0.5;
    v[2 * e + 1] = 0.5 * sgn;
    if m == 0 {
        v[4 + e] = -1.0;
    }
    i[2 * e] = 0.5;
    i[2 * e + 1] = 0.5 * sgn;
    (v, i)
}

impl TLineDiff {
    fn new(p: &Part, ln: Line) -> TLineDiff {
        let pins = [p.nets[0], p.nets[1], p.nets[2], p.nets[3], p.nets[4], p.nets[5]];
        let even = ln.even.unwrap_or(ln.m);
        let r = 0.5 * (ln.m.rdc + ln.m.r0) * ln.len;
        let te = ln.len / even.v;
        let to = ln.len / ln.m.v;
        TLineDiff {
            pins,
            r,
            rref: p.num("rref", 1e-3).max(0.0),
            even,
            hist: [Hist::new(te, te.max(to)), Hist::new(to, te.max(to))],
            ln,
            br: [0; 4],
            tran: vec![],
            dc: vec![],
            ac_h: vec![],
            tie_h: [0; 4],
        }
    }
    fn zm(&self, m: usize) -> f64 {
        if m == 0 {
            self.even.z0
        } else {
            self.ln.m.z0
        }
    }
    /// Outgoing modal waves (end A, end B) of mode m: Vport + Z Im, Vport = V - r Im.
    fn waves(&self, m: usize, x: &[f64]) -> [f64; 2] {
        let z = self.zm(m);
        let mut out = [0.0; 2];
        for (e, o) in out.iter_mut().enumerate() {
            let (cv, ci) = modal(m, e);
            let v: f64 = (0..6).map(|k| cv[k] * x[self.pins[k]]).sum();
            let i: f64 = (0..4).map(|k| ci[k] * x[self.br[k]]).sum();
            *o = v + (z - self.r) * i;
        }
        out
    }
    fn cols(&self) -> [usize; 10] {
        let p = self.pins;
        let b = self.br;
        [p[0], p[1], p[2], p[3], p[4], p[5], b[0], b[1], b[2], b[3]]
    }
}

impl Device for TLineDiff {
    fn setup(&mut self, s: &mut Setup) {
        for (k, n) in ["A1", "A2", "B1", "B2"].iter().enumerate() {
            self.br[k] = s.branch(n);
        }
        let cols = self.cols();
        let p = self.pins;
        let b = self.br;
        let mut tr = Vec::new();
        let mut dc = Vec::new();
        // KCL: I1A into A1 out of refA, ...
        for (r, c, v) in [(p[0], b[0], 1.0), (p[4], b[0], -1.0), (p[1], b[1], 1.0), (p[4], b[1], -1.0), (p[2], b[2], 1.0), (p[5], b[2], -1.0), (p[3], b[3], 1.0), (p[5], b[3], -1.0)] {
            add(&mut tr, s, r, c, v);
            add(&mut dc, s, r, c, v);
        }
        // row of (mode, end): branch b[2e + m]
        for m in 0..2 {
            let z = self.zm(m);
            for e in 0..2 {
                let row = b[2 * e + m];
                let (cv, ci) = modal(m, e);
                // tran: Vm - (z + r) Im = E
                for k in 0..6 {
                    add(&mut tr, s, row, cols[k], cv[k]);
                }
                for k in 0..4 {
                    add(&mut tr, s, row, cols[6 + k], -(z + self.r) * ci[k]);
                }
                // dc: end A row: VmA - r ImA - VmB + r ImB = 0; end B row: ImA + ImB = 0
                let (cvb, cib) = modal(m, 1);
                let (cva, cia) = modal(m, 0);
                if e == 0 {
                    for k in 0..6 {
                        add(&mut dc, s, row, cols[k], cva[k] - cvb[k]);
                    }
                    for k in 0..4 {
                        add(&mut dc, s, row, cols[6 + k], -self.r * (cia[k] - cib[k]));
                    }
                } else {
                    for k in 0..4 {
                        add(&mut dc, s, row, cols[6 + k], cia[k] + cib[k]);
                    }
                }
            }
        }
        self.tran = tr;
        self.dc = dc;
        self.ac_h.clear();
        for e in 0..2 {
            for m in 0..2 {
                let row = b[2 * e + m];
                for &c in &cols {
                    self.ac_h.push(s.entry(row, c));
                }
            }
        }
        // KCL entries for AC (same as tran): kept from `tran` (not unstamped)
        let (ra, rb) = (p[4], p[5]);
        self.tie_h = [s.entry(ra, ra), s.entry(rb, rb), s.entry(ra, rb), s.entry(rb, ra)];
    }

    fn load(&mut self, cx: &mut LoadCtx) {
        let dc = cx.dc();
        if dc && self.hist[0].is_empty() {
            for m in 0..2 {
                let w = self.waves(m, cx.x);
                self.hist[m].seed(cx.t, w);
            }
        }
        let list = if dc { &self.dc } else { &self.tran };
        for e in list {
            cx.m[e.h] += e.s;
        }
        if self.rref > 0.0 {
            let g = 1.0 / self.rref;
            cx.m[self.tie_h[0]] += g;
            cx.m[self.tie_h[1]] += g;
            cx.m[self.tie_h[2]] -= g;
            cx.m[self.tie_h[3]] -= g;
        }
        if !dc {
            for m in 0..2 {
                let tq = cx.t - self.hist[m].td;
                match self.hist[m].tail() {
                    Some((tl, wl)) if tq > tl && cx.t > tl => {
                        // step longer than the delay: interpolate towards the present wave of the other end
                        let a = ((tq - tl) / (cx.t - tl)).clamp(0.0, 1.0);
                        let z = self.zm(m);
                        for e in 0..2 {
                            let row = 2 * e + m;
                            cx.rhs[self.br[row]] += (1.0 - a) * wl[1 - e];
                            let (cv, ci) = modal(m, 1 - e);
                            let base = (2 * e + m) * 10;
                            for c in 0..6 {
                                cx.m[self.ac_h[base + c]] -= a * cv[c];
                            }
                            for c in 0..4 {
                                cx.m[self.ac_h[base + 6 + c]] -= a * (z - self.r) * ci[c];
                            }
                        }
                    }
                    _ => {
                        let w = self.hist[m].at(tq);
                        // end A sees the wave that left end B one delay ago, and vice versa
                        cx.rhs[self.br[m]] += w[1];
                        cx.rhs[self.br[2 + m]] += w[0];
                    }
                }
            }
        }
    }

    fn accept(&mut self, a: &AcceptCtx) -> bool {
        for m in 0..2 {
            let w = self.waves(m, a.x);
            if a.dc {
                self.hist[m].seed(a.t, w);
            } else {
                self.hist[m].push(a.t, w);
            }
        }
        false
    }

    fn has_breakpoints(&self) -> bool {
        true
    }

    fn next_breakpoint(&self, t: f64) -> f64 {
        self.hist[0].next_bp(t).min(self.hist[1].next_bp(t))
    }

    fn has_step_limit(&self) -> bool {
        true
    }

    fn step_limit(&self, t: f64) -> f64 {
        if self.hist.iter().any(|h| h.active(t)) {
            self.hist[0].td.min(self.hist[1].td).max(TD_WIRE)
        } else {
            f64::INFINITY
        }
    }

    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        let b = self.br;
        out[0] = x[b[0]];
        out[1] = x[b[1]];
        out[2] = x[b[2]];
        out[3] = x[b[3]];
        let tie = if self.rref > 0.0 { (x[self.pins[4]] - x[self.pins[5]]) / self.rref } else { 0.0 };
        out[4] = -x[b[0]] - x[b[1]] + tie;
        out[5] = -x[b[2]] - x[b[3]] - tie;
    }

    fn ac_load(&self, w: f64, mm: &mut [C64]) {
        // the mode rows are this device's only: replace them (KCL and the tie stay)
        let kcl = 8; // the first 8 tran stamps are KCL entries (see setup)
        unstamp(&self.tran[kcl.min(self.tran.len())..], w, mm);
        let mut k = 0;
        for e in 0..2 {
            for m in 0..2 {
                let md = if m == 0 { self.even } else { self.ln.m };
                let (g, zc) = md.gamma_zc(w);
                let p = cexp(C64::new(-g.re * self.ln.len, -g.im * self.ln.len));
                let y = C64::new(1.0, 0.0) / zc;
                // (V_e - P V_other)/Zc - I_e - P I_other = 0
                let (cv, ci) = modal(m, e);
                let (cvo, cio) = modal(m, 1 - e);
                for c in 0..10 {
                    let v = if c < 6 {
                        y * C64::new(cv[c], 0.0) - p * y * C64::new(cvo[c], 0.0)
                    } else {
                        -(C64::new(ci[c - 6], 0.0) + p * C64::new(cio[c - 6], 0.0))
                    };
                    mm[self.ac_h[k]] += v;
                    k += 1;
                }
            }
        }
    }

    fn take_state(&mut self) -> Option<Box<dyn std::any::Any>> {
        Some(Box::new(self.hist.clone()))
    }

    fn give_state(&mut self, s: Box<dyn std::any::Any>) {
        if let Ok(h) = s.downcast::<[Hist; 2]>() {
            for m in 0..2 {
                let td = self.hist[m].td;
                self.hist[m] = h[m].clone();
                self.hist[m].td = td;
            }
        }
    }
}

// ------------------------------------------------------------------ ngspice export

/// ngspice lines for a `tline` / `tline_diff` part. `base` is the sanitized element stem
/// ("XT1"), `nets` the SPICE node names of the pins.
///
/// - lossless line: `T` element (exact);
/// - constant R / G (electrical mode): `LTRA` with a `.model` (ngspice's exact lossy line);
/// - geometry losses (skin / dielectric cells): the transient ladder this engine simulates
///   (T sections, R, L, C), so ngspice runs the same approximation;
/// - `tline_diff`: modal decomposition: one T per mode, B sources forming the modal
///   voltages, F sources returning the modal currents to the conductors, the lumped end
///   resistances as R.
pub fn spice(p: &Part, base: &str, nets: &[String], out: &mut String, models: &mut String) {
    // ngspice's T sets a breakpoint one delay after a slope change when
    // |d1 - d2| >= REL max(|d1|, |d2|) + ABS. A smaller REL would land arriving edges like the
    // engine does, but with a sine into an open stub or a chain of lossy sections ngspice then
    // re-breaks every step and the run never ends, so the defaults stay (REL = 1: arriving edges
    // are interpolated, which `bspice verify` reports as PASS~ at most). Sections of a lossy ladder
    // carry smooth waves and get no slope breakpoints at all (REL >= 2 never fires): with the
    // default every section re-breaks the corners of the others and the step count explodes.
    const T_OPT: &str = "";
    const T_LADDER: &str = " REL=2";
    let num = crate::export::num;
    let ln = match line_of(p) {
        Ok(l) => l,
        Err(d) => {
            out.push_str(&format!("* {}: {}\n", p.id, d.message));
            return;
        }
    };
    let stem = base.trim_start_matches('X');
    let tie = p.num("rref", 1e-3).max(0.0);
    if p.kind == "tline" {
        let m = ln.m;
        let td = ln.len / m.v;
        if m.lossless() {
            out.push_str(&format!("T{} {} {} {} {} Z0={} TD={}{T_OPT}\n", stem, nets[0], nets[1], nets[2], nets[3], num(m.z0), num(td)));
        } else if m.ks == 0.0 && m.tan == 0.0 && m.rdc == 0.0 {
            let mname = format!("LTRA_{stem}");
            out.push_str(&format!("O{} {} {} {} {} {}\n", stem, nets[0], nets[1], nets[2], nets[3], mname));
            models.push_str(&format!(".model {} LTRA(R={} L={} G={} C={} LEN={})\n", mname, num(m.r0), num(m.l()), num(m.g0), num(m.c()), num(ln.len)));
        } else {
            let t = TLine::new(p, ln.clone());
            let name = |k: usize| if k < 4 { nets[k].clone() } else { format!("{stem}_n{}", k - 4) };
            for (k, e) in t.els.iter().enumerate() {
                match *e {
                    El::Res { a, b, g } => out.push_str(&format!("R{stem}_{k} {} {} {}\n", name(a), name(b), num(1.0 / g))),
                    El::Ind { a, b, l, .. } => out.push_str(&format!("L{stem}_{k} {} {} {}\n", name(a), name(b), num(l))),
                    El::Cap { a, b, c, .. } => out.push_str(&format!("C{stem}_{k} {} {} {}\n", name(a), name(b), num(c))),
                }
            }
            for (k, s) in t.secs.iter().enumerate() {
                out.push_str(&format!("T{stem}_{k} {} {} {} {} Z0={} TD={}{}\n", name(s.p1), name(s.r1), name(s.p2), name(s.r2), num(t.z0), num(s.hist.td), if t.secs.len() > 1 { T_LADDER } else { T_OPT }));
            }
        }
        if tie > 0.0 && nets[1] != nets[3] {
            out.push_str(&format!("R{stem}_REF {} {} {}\n", nets[1], nets[3], num(tie)));
        }
        return;
    }
    // tline_diff
    let d = TLineDiff::new(p, ln.clone());
    let (a1, a2, b1, b2, ra, rb) = (&nets[0], &nets[1], &nets[2], &nets[3], &nets[4], &nets[5]);
    // conductor end resistances: sense / inject behind them
    let inner = |pin: &String, k: &str, out: &mut String| -> String {
        if d.r > 0.0 {
            let n = format!("{stem}_{k}");
            out.push_str(&format!("R{stem}_{k} {} {} {}\n", pin, n, num(d.r)));
            n
        } else {
            pin.clone()
        }
    };
    let (i1a, i2a, i1b, i2b) = (inner(a1, "A1", out), inner(a2, "A2", out), inner(b1, "B1", out), inner(b2, "B2", out));
    for (mname, md, td) in [("E", d.even, d.hist[0].td), ("O", d.ln.m, d.hist[1].td)] {
        let mut ends = Vec::new();
        for (e, (x1, x2, rf)) in [("A", (&i1a, &i2a, ra)), ("B", (&i1b, &i2b, rb))] {
            let src = format!("{stem}_{mname}{e}s");
            let port = format!("{stem}_{mname}{e}");
            let expr = if mname == "E" { format!("0.5*(V({x1})+V({x2}))-V({rf})") } else { format!("0.5*(V({x1})-V({x2}))") };
            out.push_str(&format!("B{stem}_{mname}{e} {src} 0 V={expr}\n"));
            out.push_str(&format!("V{stem}_{mname}{e} {src} {port} 0\n"));
            // I1 = Ie + Io, I2 = Ie - Io (into the conductors, returning through the reference)
            let g2 = if mname == "E" { "1" } else { "-1" };
            out.push_str(&format!("F{stem}_{mname}{e}1 {x1} {rf} V{stem}_{mname}{e} 1\n"));
            out.push_str(&format!("F{stem}_{mname}{e}2 {x2} {rf} V{stem}_{mname}{e} {g2}\n"));
            ends.push(port);
        }
        out.push_str(&format!("T{stem}_{mname} {} 0 {} 0 Z0={} TD={}{T_OPT}\n", ends[0], ends[1], num(md.z0), num(td)));
    }
    if tie > 0.0 && ra != rb {
        out.push_str(&format!("R{stem}_REF {} {} {}\n", ra, rb, num(tie)));
    }
}
