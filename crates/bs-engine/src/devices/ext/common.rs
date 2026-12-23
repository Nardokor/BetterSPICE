//! Shared building blocks for the extended devices: smooth contacts with a
//! fixed-size transition schedule (bounce, break-before-make), R+L coils,
//! LED junctions, parameter specs and exact diagnostics.

use crate::math::CrMath as _;
use crate::circuit::Part;
use crate::device::{Edge, G2};
use crate::diag::{codes, eng, Diag};
use crate::engine::{LoadCtx, Setup};
use crate::num::{exp_lim, pnjlim, VT};
pub use crate::params::Spec;

pub const INF: f64 = f64::INFINITY;

pub const fn gt0(key: &'static str) -> Spec {
    Spec { key, min: 0.0, max: INF, open_min: true }
}
pub const fn ge0(key: &'static str) -> Spec {
    Spec { key, min: 0.0, max: INF, open_min: false }
}
pub const fn any(key: &'static str) -> Spec {
    Spec { key, min: -INF, max: INF, open_min: false }
}
pub const fn range(key: &'static str, min: f64, max: f64) -> Spec {
    Spec { key, min, max, open_min: false }
}

/// Diagnostic codes added by DEVICES_EXT.md section 0.4.
pub mod wcodes {
    pub const W_RATING: &str = "W_RATING";
    pub const W_FUSE_BLOWN: &str = "W_FUSE_BLOWN";
    pub const W_LATCH_MARGIN: &str = "W_LATCH_MARGIN";
    pub const W_LATCH_BOTH: &str = "W_LATCH_BOTH";
    pub const W_SUPPLY: &str = "W_SUPPLY";
    pub const W_NO_MODEL: &str = "W_NO_MODEL";
}

/// Contact transition time (DEVICES_EXT 0.3 `t_edge`).
pub const T_EDGE: f64 = 1e-6;

/// `W_RATING` warning: "K1 contact current 12 A exceeds imax = 10 A."
pub fn rating(id: &str, what: &str, value: f64, unit: &str, key: &str, limit: f64, t: f64) -> Diag {
    Diag::warning(
        wcodes::W_RATING,
        format!("{id} {what} {} exceeds {key} = {}.", eng(value, unit), eng(limit, unit)),
        format!("Reduce the {what} of {id} or pick a part with a higher {key}."),
    )
    .with_parts([id.to_string()])
    .at_time(t)
}

/// `E_PARAM` naming part, type, key, value and the allowed range.
pub fn param_err(p: &Part, key: &str, msg: impl Into<String>, fix: impl Into<String>) -> Diag {
    let _ = key;
    Diag::error(codes::E_PARAM, msg, fix).with_parts([p.id.clone()]).with_at(p.pins.first().copied())
}

/// `E_PARAM` for an unknown variant.
pub fn variant_err(p: &Part, allowed: &[&str]) -> Diag {
    let v = p.variant.as_deref().unwrap_or("");
    param_err(
        p,
        "variant",
        format!("{} ({}) variant {} is unknown. Allowed values: {}.", p.id, p.kind, v, allowed.join(", ")),
        format!("Set {} variant to one of {}.", p.id, allowed.join(", ")),
    )
}

/// Checks `lo < hi` for two parameters (e.g. vdrop below vpick).
pub fn order_check(p: &Part, lo_key: &str, lo: f64, hi_key: &str, hi: f64, out: &mut Vec<Diag>) {
    if lo >= hi {
        out.push(param_err(
            p,
            lo_key,
            format!("{} ({}) parameter {} = {} must be below {} = {}.", p.id, p.kind, lo_key, fmt(lo), hi_key, fmt(hi)),
            format!("Set {} {} below {}.", p.id, lo_key, fmt(hi)),
        ));
    }
}

pub fn fmt(x: f64) -> String {
    if x == 0.0 || (x.abs() >= 1e-3 && x.abs() < 1e6) {
        format!("{}", (x * 1e9).round() / 1e9)
    } else {
        format!("{x:e}")
    }
}

pub fn eng_s(t: f64) -> String {
    eng(t, "s")
}

// ------------------------------------------------------------------ contact

/// Maximum queued transitions per contact (bounce train + a make).
const QN: usize = 8;

/// A contact between two nodes. The conductance moves exponentially (linear
/// in log g, C1 smoothstep) between `goff` and `gon` over `tsw`, so the
/// stamp depends only on time: linear for Newton, exact start and end times
/// are breakpoints. Future transitions (bounce, delayed make) sit in a
/// fixed-size queue: no allocation while running.
#[derive(Clone, Debug)]
pub struct Contact {
    pub a: usize,
    pub b: usize,
    g2: G2,
    lon: f64,
    loff: f64,
    pub edge: Edge,
    q: [(f64, f64); QN],
    nq: usize,
    /// Last accepted time (for pin currents).
    t_acc: f64,
    /// Signal-dependent on resistance (analog switches): ron (1 + flat u^2),
    /// u = 2 (v(a) - vmid) / span. 0 = constant ron.
    pub flat: f64,
    pub vmid: f64,
    pub span: f64,
    hx: [usize; 2],
}

impl Contact {
    pub fn new(a: usize, b: usize, ron: f64, roff: f64, tsw: f64, closed: bool) -> Contact {
        let v = if closed { 1.0 } else { 0.0 };
        Contact { a, b, g2: G2::default(), lon: -ron.cr_ln(), loff: -roff.cr_ln(), edge: Edge::new(v, tsw), q: [(0.0, 0.0); QN], nq: 0, t_acc: 0.0, flat: 0.0, vmid: 0.0, span: 1.0, hx: [0; 2] }
    }
    pub fn setup(&mut self, s: &mut Setup) {
        self.g2 = G2::new(s, self.a, self.b);
        self.hx = [s.entry(self.a, self.a), s.entry(self.b, self.a)];
    }
    pub fn set_r(&mut self, ron: f64, roff: f64) {
        self.lon = -ron.cr_ln();
        self.loff = -roff.cr_ln();
    }
    #[inline]
    pub fn g_at(&self, t: f64) -> f64 {
        let s = self.edge.value(t);
        (self.loff + s * (self.lon - self.loff)).cr_exp()
    }
    /// (g, dg/dv(a)) with the signal-dependent on resistance.
    #[inline]
    fn g_x(&self, t: f64, va: f64) -> (f64, f64) {
        if self.flat == 0.0 {
            return (self.g_at(t), 0.0);
        }
        let s = self.edge.value(t);
        let u = 2.0 * (va - self.vmid) / self.span;
        let w = 1.0 + self.flat * u * u;
        let lon = self.lon - w.cr_ln();
        let dlon = -(self.flat * 2.0 * u * 2.0 / self.span) / w;
        let g = (self.loff + s * (lon - self.loff)).cr_exp();
        (g, g * s * dlon)
    }
    #[inline]
    pub fn load(&self, cx: &mut LoadCtx) {
        if self.flat == 0.0 {
            self.g2.conductance(cx, self.g_at(cx.t));
            return;
        }
        let va = cx.x[self.a];
        let vab = self.g2.v(cx.x);
        let (g, dg) = self.g_x(cx.t, va);
        self.g2.conductance(cx, g);
        let j = vab * dg;
        cx.m[self.hx[0]] += j;
        cx.m[self.hx[1]] -= j;
        self.g2.current(cx, -j * va);
    }
    /// Current a -> b at the last accepted point.
    #[inline]
    pub fn current(&self, x: &[f64]) -> f64 {
        self.g2.v(x) * self.g_x(self.t_acc, x[self.a]).0
    }
    /// Current a -> b at solution x and time t.
    #[inline]
    pub fn current_at(&self, x: &[f64], t: f64) -> f64 {
        self.g2.v(x) * self.g_x(t, x[self.a]).0
    }
    /// Target state (true = closed or closing).
    pub fn closed(&self) -> bool {
        self.final_target() > 0.5
    }
    fn final_target(&self) -> f64 {
        if self.nq > 0 {
            self.q[self.nq - 1].1
        } else {
            self.edge.target
        }
    }
    /// Jump to a state instantly (DC operating point, restore).
    pub fn set_now(&mut self, closed: bool) {
        let v = if closed { 1.0 } else { 0.0 };
        self.nq = 0;
        self.edge = Edge { from: v, target: v, t0: -1.0, tr: self.edge.tr };
    }
    /// Drop queued transitions.
    pub fn cancel(&mut self) {
        self.nq = 0;
    }
    fn push(&mut self, t: f64, v: f64) {
        if self.nq < QN {
            self.q[self.nq] = (t, v);
            self.nq += 1;
        }
    }
    /// Schedule a move to `closed` starting at `t` (>= now). A closing move
    /// with `bounce` > 0 chatters open/closed for `bounce` seconds and then
    /// stays closed. Previously queued moves are replaced.
    pub fn go(&mut self, t: f64, closed: bool, bounce: f64) {
        self.nq = 0;
        let v = if closed { 1.0 } else { 0.0 };
        if !closed || bounce <= 0.0 {
            self.push(t, v);
            return;
        }
        // DEVICES_EXT 0.3: three bounce openings inside [t, t + bounce] at
        // 10-25 %, 45-55 % and 75-80 % of the window
        const F: [(f64, f64); 7] = [(0.0, 1.0), (0.10, 0.0), (0.25, 1.0), (0.45, 0.0), (0.55, 1.0), (0.75, 0.0), (0.80, 1.0)];
        for (f, x) in F {
            self.push(t + f * bounce, x);
        }
    }
    /// Apply due transitions at the accepted time `t`. True = state changed.
    pub fn accept(&mut self, t: f64) -> bool {
        self.t_acc = t;
        let mut ch = false;
        let eps = 1e-15 + t.abs() * 1e-13;
        let mut k = 0;
        while k < self.nq && self.q[k].0 <= t + eps {
            let v = self.q[k].1;
            if v != self.edge.target {
                self.edge.go(t, v);
                ch = true;
            }
            k += 1;
        }
        if k > 0 {
            self.q.copy_within(k..self.nq, 0);
            self.nq -= k;
        }
        ch
    }
    pub fn next_breakpoint(&self, t: f64) -> f64 {
        let mut b = self.edge.next_breakpoint(t);
        if self.nq > 0 && self.q[0].0 > t && self.q[0].0 < b {
            b = self.q[0].0;
        }
        b
    }
    /// Last accepted time seen by this contact.
    pub fn t_acc(&self) -> f64 {
        self.t_acc
    }
    /// Fraction 0..1 of closure at the last accepted time (UI).
    pub fn closure(&self) -> f64 {
        self.edge.value(self.t_acc)
    }
}

// --------------------------------------------------------------------- coil

/// Coil: resistance `r` in series with inductance `l`, as a branch current
/// unknown (works with r = 0 and with l = 0).
#[derive(Clone, Debug, Default)]
pub struct Coil {
    pub a: usize,
    pub b: usize,
    pub br: usize,
    pub r: f64,
    pub l: f64,
    st: usize,
    h: [usize; 5],
}

impl Coil {
    pub fn new(a: usize, b: usize, r: f64, l: f64) -> Coil {
        Coil { a, b, r, l, ..Coil::default() }
    }
    pub fn setup(&mut self, s: &mut Setup, what: &str) {
        self.br = s.branch(what);
        let (a, b, br) = (self.a, self.b, self.br);
        self.h = [s.entry(a, br), s.entry(b, br), s.entry(br, a), s.entry(br, b), s.entry(br, br)];
        self.st = s.state_flux();
    }
    #[inline]
    pub fn load(&self, cx: &mut LoadCtx) {
        self.load_l(cx, self.l);
    }
    /// Stamp with inductance `l` (flux state l * i: a changing L acts as d(L i)/dt).
    #[inline]
    pub fn load_l(&self, cx: &mut LoadCtx, l: f64) {
        let h = &self.h;
        cx.m[h[0]] += 1.0;
        cx.m[h[1]] -= 1.0;
        cx.m[h[2]] += 1.0;
        cx.m[h[3]] -= 1.0;
        let i = cx.x[self.br];
        let f = l * i;
        let (c, ag0) = cx.integrate(self.st, f);
        // tiny series resistance keeps an ideal coil well posed at DC
        cx.m[h[4]] -= self.r.max(1e-6) + ag0 * l;
        cx.rhs[self.br] += c - ag0 * f;
    }
    /// Current into pin a.
    #[inline]
    pub fn i(&self, x: &[f64]) -> f64 {
        x[self.br]
    }
    /// Matrix handle of the (branch, branch) entry.
    pub fn h_br_br(&self) -> usize {
        self.h[4]
    }
}

// ---------------------------------------------------------------------- LED

/// LED / IR emitter junction: i = is (exp(v / (n VT)) - 1), with `is` fitted
/// so that the forward voltage is `vf` at `iref`; series resistance `rs`
/// folded in through an internal node when > 0 (not used by default).
#[derive(Clone, Debug, Default)]
pub struct Led {
    pub a: usize,
    pub k: usize,
    pub is: f64,
    pub vte: f64,
    vcrit: f64,
    g2: G2,
    vd: f64,
    id: f64,
    gd: f64,
}

impl Led {
    pub fn new(a: usize, k: usize, vf: f64, iref: f64, n: f64) -> Led {
        let vte = n * VT;
        let is = iref / (vf / vte).cr_exp();
        let vcrit = vte * (vte / (std::f64::consts::SQRT_2 * is)).cr_ln();
        Led { a, k, is, vte, vcrit, ..Led::default() }
    }
    /// Junction with a given saturation current and emission coefficient.
    pub fn with_is(a: usize, k: usize, is: f64, n: f64) -> Led {
        let vte = n * VT;
        let vcrit = vte * (vte / (std::f64::consts::SQRT_2 * is)).cr_ln();
        Led { a, k, is, vte, vcrit, ..Led::default() }
    }
    pub fn setup(&mut self, s: &mut Setup) {
        self.g2 = G2::new(s, self.a, self.k);
    }
    fn iv(&self, v: f64) -> (f64, f64) {
        if v < -5.0 * self.vte {
            // reverse: saturation current plus leakage
            (-self.is + 1e-12 * v, 1e-12)
        } else {
            let (e, de) = exp_lim(v / self.vte);
            (self.is * (e - 1.0) + 1e-12 * v, self.is * de / self.vte + 1e-12)
        }
    }
    /// Stamp at the guess; returns (vd used, id, gd) for coupled stamps.
    pub fn load(&mut self, cx: &mut LoadCtx) -> (f64, f64, f64) {
        let mut vd = cx.x[self.a] - cx.x[self.k];
        if cx.init {
            vd = self.vcrit.min(1.0);
        } else {
            let (v2, lim) = pnjlim(vd, self.vd, self.vte, self.vcrit);
            vd = v2;
            cx.noncon |= lim;
        }
        let (id, gd) = self.iv(vd);
        let (id, gd) = (id + cx.gmin * vd, gd + cx.gmin);
        self.vd = vd;
        self.id = id;
        self.gd = gd;
        self.g2.conductance(cx, gd);
        self.g2.current(cx, id - gd * vd);
        (vd, id, gd)
    }
    pub fn converged(&self, x: &[f64]) -> bool {
        let vd = x[self.a] - x[self.k];
        let ihat = self.id + self.gd * (vd - self.vd);
        let tol = 1e-3 * ihat.abs().max(self.id.abs()) + 1e-12;
        (ihat - self.id).abs() <= tol
    }
    /// Current a -> k at solution x.
    pub fn current(&self, x: &[f64]) -> f64 {
        self.iv(x[self.a] - x[self.k]).0
    }
}

/// Logic level of `v` against `vth` (true = high).
#[inline]
pub fn level(v: f64, vth: f64) -> bool {
    v > vth
}

// ----------------------------------------------------------------- armature

/// Mechanical actuator position `a` in [0, 1] (DEVICES_EXT 0.3): moves at
/// 1/t_up towards 1 or 1/t_dn towards 0, piecewise linear in time, so every
/// threshold crossing time is exact (a breakpoint).
#[derive(Clone, Copy, Debug)]
pub struct Armature {
    pub a0: f64,
    pub t0: f64,
    /// +1 towards 1, -1 towards 0, 0 held.
    pub dir: i8,
    pub t_up: f64,
    pub t_dn: f64,
}

/// NC contacts are closed while a < NC_LEVEL, NO contacts while a > NO_LEVEL.
pub const NC_LEVEL: f64 = 0.4;
pub const NO_LEVEL: f64 = 0.95;
/// Small overshoot so a breakpoint lands just past a contact level.
const OVER: f64 = 1e-7;

impl Armature {
    pub fn new(a: f64, t_up: f64, t_dn: f64) -> Armature {
        Armature { a0: a, t0: 0.0, dir: 0, t_up: t_up.max(1e-9), t_dn: t_dn.max(1e-9) }
    }
    pub fn value(&self, t: f64) -> f64 {
        let dt = (t - self.t0).max(0.0);
        match self.dir {
            1 => (self.a0 + dt / self.t_up).min(1.0),
            -1 => (self.a0 - dt / self.t_dn).max(0.0),
            _ => self.a0,
        }
    }
    /// Change the drive at time t (continuous position).
    pub fn drive(&mut self, t: f64, dir: i8) {
        if dir == self.dir {
            return;
        }
        self.a0 = self.value(t);
        self.t0 = t;
        self.dir = dir;
    }
    pub fn set_now(&mut self, a: f64) {
        self.a0 = a;
        self.dir = 0;
    }
    /// Is the armature still travelling at t?
    pub fn moving(&self, t: f64) -> bool {
        let a = self.value(t);
        (self.dir == 1 && a < 1.0) || (self.dir == -1 && a > 0.0)
    }
    /// Time at which `a` reaches `x` in the present motion (if after t).
    fn time_to(&self, x: f64) -> f64 {
        match self.dir {
            1 if x > self.a0 && x <= 1.0 => self.t0 + (x - self.a0) * self.t_up,
            -1 if x < self.a0 && x >= 0.0 => self.t0 + (self.a0 - x) * self.t_dn,
            _ => f64::INFINITY,
        }
    }
    /// Next time after t at which a crosses a contact level or reaches an end.
    pub fn next_breakpoint(&self, t: f64) -> f64 {
        if self.dir == 0 {
            return f64::INFINITY;
        }
        let d = self.dir as f64 * OVER;
        let mut b = f64::INFINITY;
        for x in [NC_LEVEL + d, NO_LEVEL + d, 0.0, 1.0] {
            let tx = self.time_to(x.clamp(0.0, 1.0));
            if tx > t && tx < b {
                b = tx;
            }
        }
        b
    }
}

// ------------------------------------------------------------- thermal node

/// Thermal node (DEVICES_EXT 0.3): `cth dT/dt = P_self - (T - t_amb)/rth`. The internal unknown holds the
/// self-heating rise T - t_amb (K), so a zero state is the ambient temperature: a circuit started at rest (live
/// view, `sim.start: "rest"`) begins at t_amb, not at 0 degC, and moving the ambient slider moves T at once (only
/// the self-heating has the thermal time constant). The caller stamps P_self (and its Jacobian) into row `n`;
/// the Jacobian against the rise is the one against T.
#[derive(Clone, Copy, Debug, Default)]
pub struct Thermal {
    pub n: usize,
    pub rth: f64,
    pub cth: f64,
    pub t_amb: f64,
    st: usize,
    hnn: usize,
}

impl Thermal {
    pub fn new(rth: f64, cth: f64, t_amb: f64) -> Thermal {
        Thermal { rth, cth, t_amb, ..Thermal::default() }
    }
    pub fn setup(&mut self, s: &mut Setup) {
        self.n = s.internal("T");
        self.hnn = s.entry(self.n, self.n);
        self.st = s.state_charge();
    }
    /// Stamp the heat capacity and the loss to ambient.
    pub fn load(&self, cx: &mut LoadCtx) {
        let g = 1.0 / self.rth;
        let t = cx.x[self.n];
        cx.m[self.hnn] += g;
        let q = self.cth * t;
        let (cq, ag0) = cx.integrate(self.st, q);
        if ag0 != 0.0 {
            cx.m[self.hnn] += ag0 * self.cth;
            cx.rhs[self.n] -= cq - ag0 * self.cth * t;
        }
    }
    /// Temperature (degC).
    #[inline]
    pub fn t(&self, x: &[f64]) -> f64 {
        self.t_amb + x[self.n]
    }
    /// Matrix handle of the (T, T) entry.
    pub fn hnn(&self) -> usize {
        self.hnn
    }
}

// --------------------------------------------------------------------- NPN

/// Ebers-Moll transport NPN (is, bf, br; no Early, no charge) with SPICE
/// junction limiting. Nodes c, b, e (b may be an internal node).
#[derive(Clone, Debug, Default)]
pub struct Npn {
    pub c: usize,
    pub b: usize,
    pub e: usize,
    pub is: f64,
    pub bf: f64,
    pub br: f64,
    /// Base-emitter leakage conductance (keeps internal base nodes well posed).
    pub gbe: f64,
    vcrit: f64,
    h: [usize; 9],
    vbe: f64,
    vbc: f64,
    ic: f64,
    ib: f64,
    gmin: f64,
}

impl Npn {
    pub fn new(c: usize, b: usize, e: usize, is: f64, bf: f64, br: f64) -> Npn {
        let vcrit = VT * (VT / (std::f64::consts::SQRT_2 * is)).cr_ln();
        Npn { c, b, e, is, bf, br, vcrit, ..Npn::default() }
    }
    pub fn setup(&mut self, s: &mut Setup) {
        let n = [self.c, self.b, self.e];
        let mut k = 0;
        for &r in &n {
            for &c in &n {
                self.h[k] = s.entry(r, c);
                k += 1;
            }
        }
    }
    /// (ic, ib, dic/dvbe, dic/dvbc, dib/dvbe, dib/dvbc)
    fn eval(&self, vbe: f64, vbc: f64, gmin: f64) -> (f64, f64, f64, f64, f64, f64) {
        let (ebe, dbe) = exp_lim(vbe / VT);
        let (ebc, dbc) = exp_lim(vbc / VT);
        let gf = self.is * dbe / VT;
        let gr = self.is * dbc / VT;
        let ic = self.is * (ebe - ebc) - self.is / self.br * (ebc - 1.0) - gmin * vbc;
        let ib = self.is / self.bf * (ebe - 1.0) + self.is / self.br * (ebc - 1.0) + gmin * (vbe + vbc) + self.gbe * vbe;
        (ic, ib, gf, -gr * (1.0 + 1.0 / self.br) - gmin, gf / self.bf + gmin + self.gbe, gr / self.br + gmin)
    }
    pub fn load(&mut self, cx: &mut LoadCtx) {
        let x = cx.x;
        let (mut vbe, mut vbc) = (x[self.b] - x[self.e], x[self.b] - x[self.c]);
        if cx.init {
            vbe = 0.0;
            vbc = 0.0;
        } else {
            let (v1, l1) = pnjlim(vbe, self.vbe, VT, self.vcrit);
            let (v2, l2) = pnjlim(vbc, self.vbc, VT, self.vcrit);
            vbe = v1;
            vbc = v2;
            cx.noncon |= l1 || l2;
        }
        let (ic, ib, a, b, c, d) = self.eval(vbe, vbc, cx.gmin);
        self.vbe = vbe;
        self.vbc = vbc;
        self.ic = ic;
        self.ib = ib;
        self.gmin = cx.gmin;
        // d/d(vc, vb, ve): vbe = vb - ve, vbc = vb - vc
        let jc = [-b, a + b, -a];
        let jb = [-d, c + d, -c];
        let je = [-(jc[0] + jb[0]), -(jc[1] + jb[1]), -(jc[2] + jb[2])];
        let ie = -(ic + ib);
        let rows = [(self.c, jc, ic), (self.b, jb, ib), (self.e, je, ie)];
        let v = [x[self.c], x[self.b], x[self.e]];
        // the linearization point uses the limited voltages: v_lin = (vb - vbc, vb, vb - vbe)
        let vb = v[1];
        let vl = [vb - vbc, vb, vb - vbe];
        for (r, (node, j, i)) in rows.iter().enumerate() {
            let mut jv = 0.0;
            for k in 0..3 {
                cx.m[self.h[3 * r + k]] += j[k];
                jv += j[k] * vl[k];
            }
            cx.rhs[*node] -= i - jv;
        }
    }
    pub fn converged(&self, x: &[f64]) -> bool {
        let vbe = x[self.b] - x[self.e];
        let vbc = x[self.b] - x[self.c];
        let (ic, _, a, b, _, _) = self.eval(self.vbe, self.vbc, self.gmin);
        let ihat = ic + a * (vbe - self.vbe) + b * (vbc - self.vbc);
        let _ = self.ib;
        (ihat - self.ic).abs() <= 1e-3 * ihat.abs().max(self.ic.abs()) + 1e-12
    }
    /// (ic, ib) into c and b at solution x.
    pub fn currents(&self, x: &[f64]) -> (f64, f64) {
        let (ic, ib, ..) = self.eval(x[self.b] - x[self.e], x[self.b] - x[self.c], 1e-12);
        (ic, ib)
    }
}

// ----------------------------------------------------------- logic families

/// Logic family (DEVICES_EXT 0.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Hc,
    Hct,
    Ahc,
    Lvc,
    Cd4000,
    Ls,
}

pub const FAMILIES: &[&str] = &["hc", "hct", "ahc", "lvc", "cd4000", "ls"];

impl Family {
    pub fn parse(s: &str) -> Option<Family> {
        Some(match s {
            "hc" => Family::Hc,
            "hct" => Family::Hct,
            "ahc" => Family::Ahc,
            "lvc" => Family::Lvc,
            "cd4000" => Family::Cd4000,
            "ls" => Family::Ls,
            _ => return None,
        })
    }
    pub fn of(p: &Part, default: Family) -> Family {
        p.str("family").and_then(Family::parse).unwrap_or(default)
    }
    /// (VIL, VIH) at supply vcc.
    pub fn levels(self, vcc: f64) -> (f64, f64) {
        match self {
            Family::Hc | Family::Ahc | Family::Cd4000 => (0.3 * vcc, 0.7 * vcc),
            Family::Lvc if vcc < 2.7 => (0.35 * vcc, 0.65 * vcc),
            Family::Hct | Family::Ls | Family::Lvc => (0.8, 2.0),
        }
    }
    /// Mid-band snap threshold (non-Schmitt inputs).
    pub fn vth(self, vcc: f64) -> f64 {
        let (l, h) = self.levels(vcc);
        0.5 * (l + h)
    }
    /// Output resistances (high side, low side) at supply vcc.
    pub fn rout(self, vcc: f64) -> (f64, f64) {
        match self {
            Family::Hc | Family::Hct => (50.0, 40.0),
            Family::Ahc => (25.0, 20.0),
            Family::Lvc => (15.0, 12.0),
            Family::Cd4000 => {
                let r = 500.0 * 5.0 / vcc.max(1.0);
                (r, r)
            }
            Family::Ls => (100.0, 25.0),
        }
    }
    /// Edge time at supply vcc.
    pub fn tr(self, vcc: f64) -> f64 {
        match self {
            Family::Hc | Family::Hct => 6e-9,
            Family::Ahc => 3e-9,
            Family::Lvc => 2e-9,
            Family::Cd4000 => 50e-9 * 5.0 / vcc.max(1.0),
            Family::Ls => 8e-9,
        }
    }
    /// Typical propagation delay at supply vcc.
    pub fn tpd(self, vcc: f64) -> f64 {
        match self {
            Family::Hc => 9e-9,
            Family::Hct => 12e-9,
            Family::Ahc => 5e-9,
            Family::Lvc => 4e-9,
            Family::Cd4000 => 100e-9 * 5.0 / vcc.max(1.0),
            Family::Ls => 10e-9,
        }
    }
    /// Quiescent supply current.
    pub fn icc(self) -> f64 {
        match self {
            Family::Hc | Family::Hct | Family::Ahc => 2e-6,
            Family::Lvc | Family::Cd4000 => 1e-6,
            Family::Ls => 4e-3,
        }
    }
    /// 5 V tolerant inputs (no clamp to VCC).
    pub fn tolerant(self) -> bool {
        matches!(self, Family::Lvc | Family::Ls)
    }
    /// Supply range (min, max).
    pub fn vrange(self) -> (f64, f64) {
        match self {
            Family::Hc => (2.0, 6.0),
            Family::Hct => (4.5, 5.5),
            Family::Ahc => (2.0, 5.5),
            Family::Lvc => (1.65, 5.5),
            Family::Cd4000 => (3.0, 18.0),
            Family::Ls => (4.75, 5.25),
        }
    }
}

/// Check a `family` string parameter.
pub fn check_family(p: &Part, out: &mut Vec<Diag>) {
    if let Some(f) = p.p.get("family") {
        let ok = f.as_str().is_some_and(|s| Family::parse(s).is_some());
        if !ok {
            out.push(param_err(
                p,
                "family",
                format!("{} ({}) parameter family = {} is unknown. Allowed values: {}.", p.id, p.kind, f, FAMILIES.join(", ")),
                format!("Set {} family to one of {}.", p.id, FAMILIES.join(", ")),
            ));
        }
    }
}

/// `W_SUPPLY` warning.
pub fn supply_warn(id: &str, v: f64, lo: f64, hi: f64, t: f64) -> Diag {
    let (what, lim) = if v < lo { ("below its minimum", lo) } else { ("above its maximum", hi) };
    Diag::warning(
        wcodes::W_SUPPLY,
        format!("{id} supply is {}, {what} {}.", eng(v, "V"), eng(lim, "V")),
        format!("Power {id} from {} to {}.", eng(lo, "V"), eng(hi, "V")),
    )
    .with_parts([id.to_string()])
    .at_time(t)
}

// -------------------------------------------------------------- drive stamp

/// Norton output referenced to two supply nodes: the source sits at
/// `w vh + (1 - w) vl + c` behind conductance `g`, and its current is
/// returned to the h and l nodes in the proportions w and 1 - w, so KCL
/// holds at the part (output current comes from its supply pins).
#[derive(Clone, Copy, Debug, Default)]
pub struct Drive {
    pub o: usize,
    pub h: usize,
    pub l: usize,
    hd: [usize; 9],
}

impl Drive {
    pub fn new(o: usize, h: usize, l: usize) -> Drive {
        Drive { o, h, l, hd: [0; 9] }
    }
    pub fn setup(&mut self, s: &mut Setup) {
        let n = [self.o, self.h, self.l];
        let mut k = 0;
        for &r in &n {
            for &c in &n {
                self.hd[k] = s.entry(r, c);
                k += 1;
            }
        }
    }
    #[inline]
    pub fn load(&self, cx: &mut LoadCtx, g: f64, w: f64, c: f64) {
        // i = g (vo - w vh - (1-w) vl - c); rows: o +i, h -w i, l -(1-w) i
        let jrow = [g, -g * w, -g * (1.0 - w)];
        let wr = [1.0, -w, -(1.0 - w)];
        for r in 0..3 {
            for k in 0..3 {
                cx.m[self.hd[3 * r + k]] += wr[r] * jrow[k];
            }
        }
        let i0 = -g * c;
        cx.rhs[self.o] -= i0;
        cx.rhs[self.h] += w * i0;
        cx.rhs[self.l] += (1.0 - w) * i0;
    }
    /// (into o, into h, into l) at solution x.
    #[inline]
    pub fn currents(&self, x: &[f64], g: f64, w: f64, c: f64) -> (f64, f64, f64) {
        let i = g * (x[self.o] - w * x[self.h] - (1.0 - w) * x[self.l] - c);
        (i, -w * i, -(1.0 - w) * i)
    }
}

// ------------------------------------------------------------ leak wrapper

/// Wraps a device and adds 1 nS from the given pins to a reference pin, so
/// pins the model does not drive (unused inputs, timing pins) are defined.
pub struct WithLeaks {
    inner: Box<dyn crate::device::Device>,
    nets: Vec<usize>,
    leaks: Vec<(G2, usize, usize)>,
}

impl WithLeaks {
    pub fn wrap(inner: Box<dyn crate::device::Device>, p: &Part, pins: &[usize], to: usize) -> Box<dyn crate::device::Device> {
        Box::new(WithLeaks { inner, nets: p.nets.clone(), leaks: pins.iter().map(|&k| (G2::default(), k, to)).collect() })
    }
}

impl crate::device::Device for WithLeaks {
    fn setup(&mut self, s: &mut Setup) {
        self.inner.setup(s);
        for (g, a, b) in self.leaks.iter_mut() {
            *g = G2::new(s, self.nets[*a], self.nets[*b]);
        }
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        self.inner.load(cx);
        for (g, _, _) in &self.leaks {
            g.conductance(cx, 1e-9);
        }
    }
    fn converged(&self, x: &[f64]) -> bool {
        self.inner.converged(x)
    }
    fn event(&self, a: &crate::engine::AcceptCtx) -> bool {
        self.inner.event(a)
    }
    fn accept(&mut self, a: &crate::engine::AcceptCtx) -> bool {
        self.inner.accept(a)
    }
    fn has_breakpoints(&self) -> bool {
        self.inner.has_breakpoints()
    }
    fn next_breakpoint(&self, t: f64) -> f64 {
        self.inner.next_breakpoint(t)
    }
    fn max_step(&self) -> f64 {
        self.inner.max_step()
    }
    fn pin_currents(&self, x: &[f64], st: &crate::engine::States, out: &mut [f64]) {
        self.inner.pin_currents(x, st, out);
        for (g, a, b) in &self.leaks {
            let i = g.v(x) * 1e-9;
            out[*a] += i;
            out[*b] -= i;
        }
    }
    fn ui_state(&self, x: &[f64]) -> f64 {
        self.inner.ui_state(x)
    }
    fn update(&mut self, p: &Part) -> Result<bool, Diag> {
        self.inner.update(p)
    }
    fn digital(&self, out: &mut Vec<crate::device::DigitalValue>) {
        self.inner.digital(out)
    }
    fn readouts(&self, x: &[f64], out: &mut Vec<(&'static str, f64)>) {
        self.inner.readouts(x, out)
    }
    fn take_diags(&mut self) -> Vec<Diag> {
        self.inner.take_diags()
    }
    fn save(&self) -> Vec<f64> {
        self.inner.save()
    }
    fn restore(&mut self, s: &[f64]) {
        self.inner.restore(s)
    }
}

// ------------------------------------------------- FD block with step limiting

/// Like `FdBlock`, but the linearization point of selected node voltages is
/// step-limited against the previous iterate, with bracketing: while steps
/// are being limited, each iterate that Newton leaves upwards is a lower
/// bound and each one it leaves downwards an upper bound, and an iterate
/// outside the bracket is replaced by its midpoint (bisection). For
/// behavioural parts whose output saturates flat on both sides (regulators
/// in current limit / sink limit, error amplifiers at their clamps):
/// Newton's jump from a flat region is otherwise unbounded and bounces
/// between the two flat regions forever.
#[derive(Clone, Debug, Default)]
pub struct FdLim {
    pub nodes: Vec<usize>,
    h: Vec<usize>,
    /// (block index, reference block index) of each limited voltage
    lim: Vec<(usize, usize)>,
    last: Vec<f64>,
    lo: Vec<f64>,
    hi: Vec<f64>,
    dv0: f64,
    v: Vec<f64>,
    i0: Vec<f64>,
    i1: Vec<f64>,
    /// difference the Jacobian with the doctor's fine step (1e-9 V per volt) in every solve, not only the patient one
    fine: bool,
}

impl FdLim {
    /// The fine difference step in every solve: for a block whose currents turn over within a few microvolts (the ldo's
    /// pass element between source and sink, 10 uA through its 0.5 ohm dropout resistance: 5 uV), where the 1 uV step
    /// spans a good part of the knee and Newton, on that secant, failed at all but 1e-13 s steps whenever IN and OUT
    /// were within a few microvolts of each other.
    pub fn fine(mut self) -> FdLim {
        self.fine = true;
        self
    }
    /// `lim`: pairs (node index, reference node index) into `nodes` whose
    /// difference moves by at most `dv0` per Newton iteration.
    pub fn new(s: &mut Setup, nodes: &[usize], lim: &[(usize, usize)], dv0: f64) -> FdLim {
        let n = nodes.len();
        let mut h = Vec::with_capacity(n * n);
        for &r in nodes {
            for &c in nodes {
                h.push(s.entry(r, c));
            }
        }
        let m = lim.len();
        FdLim {
            nodes: nodes.to_vec(),
            h,
            lim: lim.to_vec(),
            last: vec![f64::NAN; m],
            lo: vec![f64::NEG_INFINITY; m],
            hi: vec![f64::INFINITY; m],
            dv0,
            v: vec![0.0; n],
            i0: vec![0.0; n],
            i1: vec![0.0; n],
            fine: false,
        }
    }
    /// Whether the block's currents at the solution `x` are those of the last linearization, within 0.1 % and `abs` A. The
    /// node voltages alone settle to 0.1 %: behind a stiff output (50 S) the currents are then still microamperes off.
    pub fn settled<F: FnMut(&[f64], &mut [f64])>(&self, x: &[f64], abs: f64, mut f: F) -> bool {
        let v: Vec<f64> = self.nodes.iter().map(|&n| x[n]).collect();
        let mut i = vec![0.0; v.len()];
        f(&v, &mut i);
        i.iter().zip(&self.i0).all(|(a, b)| (a - b).abs() <= 1e-3 * a.abs().max(b.abs()) + abs)
    }
    pub fn load<F: FnMut(&[f64], &mut [f64])>(&mut self, cx: &mut LoadCtx, f: F) {
        self.load_from(cx, None, f)
    }
    /// `load` with the voltage of one block node set for the linearization point (`from`: block index, volts): a first guess
    /// for an iterate that the solver's own cannot give. The solve goes on from there.
    pub fn load_from<F: FnMut(&[f64], &mut [f64])>(&mut self, cx: &mut LoadCtx, from: Option<(usize, f64)>, mut f: F) {
        let n = self.nodes.len();
        for (k, &node) in self.nodes.iter().enumerate() {
            self.v[k] = cx.x[node];
        }
        if cx.init {
            for k in 0..self.lim.len() {
                self.last[k] = f64::NAN;
                self.lo[k] = f64::NEG_INFINITY;
                self.hi[k] = f64::INFINITY;
            }
        }
        // linearization point: limited copies of the selected node voltages
        for k in 0..self.lim.len() {
            let (a, r) = self.lim[k];
            let d = self.v[a] - self.v[r];
            let last = self.last[k];
            let mut dl = d;
            if last.is_finite() {
                let step = d - last;
                let inside = d > self.lo[k] && d < self.hi[k];
                if step.abs() > self.dv0 || !inside {
                    if step > 0.0 {
                        self.lo[k] = self.lo[k].max(last);
                    } else {
                        self.hi[k] = self.hi[k].min(last);
                    }
                    dl = if self.lo[k].is_finite() && self.hi[k].is_finite() {
                        0.5 * (self.lo[k] + self.hi[k])
                    } else {
                        last + step.signum() * self.dv0
                    };
                    if self.hi[k] - self.lo[k] < 1e-9 {
                        // collapsed bracket (the other nodes moved): start over from here
                        self.lo[k] = f64::NEG_INFINITY;
                        self.hi[k] = f64::INFINITY;
                    }
                    cx.noncon = true;
                } else {
                    // an ordinary Newton step: the bracket has done its job
                    self.lo[k] = f64::NEG_INFINITY;
                    self.hi[k] = f64::INFINITY;
                }
            }
            self.v[a] = self.v[r] + dl;
            self.last[k] = dl;
        }
        if let Some((k, v)) = from {
            self.v[k] = v;
            cx.noncon = true;
        }
        for x in self.i0.iter_mut() {
            *x = 0.0;
        }
        f(&self.v, &mut self.i0);
        // stamp i(v_lin) + J (x - v_lin)
        let mut jv = vec![0.0; n];
        for c in 0..n {
            if self.nodes[c] == 0 {
                continue;
            }
            let vc = self.v[c];
            // the doctor's patient solve: a perturbation of 1e-6 V moves the current of a stiff output (a regulator's 0.05
            // ohm) by 20 uA, across the 1 uA knee of its sink cut-off, and Newton stalls on that secant at a tight reltol
            let d = if cx.fine_fd || self.fine { 1e-9 } else { 1e-6 } * vc.abs().max(1.0);
            self.v[c] = vc + d;
            for x in self.i1.iter_mut() {
                *x = 0.0;
            }
            f(&self.v, &mut self.i1);
            self.v[c] = vc;
            for r in 0..n {
                let j = (self.i1[r] - self.i0[r]) / d;
                if j != 0.0 {
                    cx.m[self.h[r * n + c]] += j;
                    jv[r] += j * vc;
                }
            }
        }
        for r in 0..n {
            cx.rhs[self.nodes[r]] -= self.i0[r] - jv[r];
        }
    }
}

/// The small-signal form of a regulator's PSRR (`reg` kind ldo, `ldo` with `psrr_db`): the output follows the input's
/// difference from its average (time constant `tau`, 1 ms unless the part sets `psrr_fc`), a state the device moves in
/// `accept`, so the linearization (G + sC at the operating point) holds the average fixed and the AC gain from the input
/// was psrr at every frequency (HH6) where the transient, the DC operating point and the ngspice export (an RC) give
/// psrr x j w tau / (1 + j w tau). `ac_load` adds the average's share: d(currents)/d(average) x 1 / (1 + j w tau) on the
/// input's columns. The derivative is taken at the DC operating point (`set`, from `accept`).
#[derive(Clone, Debug, Default)]
pub struct PsrrLag {
    /// per block row: the handles of (row, input +) and (row, input -)
    h: Vec<(usize, usize)>,
    /// d(current into the block at the row)/d(average), sign of the input included
    d: Vec<f64>,
    /// time constant of the input average (s): 1 / (2 pi psrr_fc)
    tau: f64,
}

/// The time constant of the PSRR's input average (s) when the part sets no `psrr_fc` (the 1 ms average).
pub const PSRR_TAU: f64 = 1e-3;

/// The corner frequency (Hz) of the default input average: 1 / (2 pi 1 ms) = 159.15 Hz.
pub const PSRR_FC: f64 = 1.0 / (2.0 * std::f64::consts::PI * PSRR_TAU);

impl PsrrLag {
    /// `rows`: the block's nodes (the rows its currents go to); `a`, `b`: the input's + and - nodes (themselves among
    /// the rows, so no new matrix entries); `tau`: the time constant of the input average (s).
    pub fn new(s: &mut Setup, rows: &[usize], a: usize, b: usize, tau: f64) -> PsrrLag {
        PsrrLag { h: rows.iter().map(|&r| (s.entry(r, a), s.entry(r, b))).collect(), d: Vec::new(), tau }
    }
    /// The derivative of the block's currents with respect to the average (`d[k]` per row, times the sign that turns the
    /// node voltages into the average's input), or none (the term is off).
    pub fn set(&mut self, d: Option<Vec<f64>>) {
        self.d = d.unwrap_or_default();
    }
    pub fn active(&self) -> bool {
        self.d.iter().any(|&x| x != 0.0)
    }
    pub fn stamp(&self, w: f64, m: &mut [crate::num::C64]) {
        if self.d.len() != self.h.len() {
            return;
        }
        let one = crate::num::C64::new(1.0, 0.0);
        let hl = one / crate::num::C64::new(1.0, w * self.tau);
        for (k, &(ha, hb)) in self.h.iter().enumerate() {
            let y = hl * crate::num::C64::new(self.d[k], 0.0);
            if ha != 0 {
                m[ha] += y;
            }
            if hb != 0 {
                m[hb] -= y;
            }
        }
    }
}

/// C1 soft ramp: 0 below 0, x^2 / (2 w) on 0 .. w, x - w / 2 above (no tail
/// below the knee, unlike the hyperbola). Returns (value, slope).
#[inline]
pub fn ramp2(x: f64, w: f64) -> (f64, f64) {
    if x <= 0.0 {
        (0.0, 0.0)
    } else if x < w {
        (x * x / (2.0 * w), x / w)
    } else {
        (x - 0.5 * w, 1.0)
    }
}
