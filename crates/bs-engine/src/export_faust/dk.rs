//! The nodal DK method of the Faust export (method `dk`, phase 2 of the work): the circuit
//! with its distortion, as a state-space system around a small set of nonlinear ports.
//!
//! The linear part of the circuit is the engine's own: every part that is not a port contributes its G and C at the
//! operating point ([`crate::engine::Engine::linearize_device`]), so resistors, capacitors, inductors, transformers,
//! controlled sources and the op-amp macro model (linearized: its gain-bandwidth stays, its rails go) need no code
//! here. The ports are the parts whose distortion the program keeps:
//!
//! - a diode or LED: one port, its junction current behind RS;
//! - a BJT: two ports (base-emitter and base-collector), the Gummel-Poon currents behind RB, RC and RE (RB
//!   bias-dependent with RBM and IRB: a third quantity, the voltage the base resistance adds to RB's);
//! - a JFET: two ports (gate-source and gate-drain), the gate diodes and the drain current behind RS and RD;
//! - an analog multiplier (`mult`): a voltage source driven by the product of its two input voltages.
//!
//! A port's junction charges (depletion, diffusion) are quantities of the port too, in coulombs: the trapezoidal rule
//! takes their current, `2/T Q~ - 4/T y'`, with one state `y = Q~ - y'` each, so the capacitances follow the bias. With
//! the `table` and `omega` solvers, which take one port quantity, they are linear capacitors at the operating point. A
//! BJT whose base resistance carries charge currents it cannot take in rs (RBM, IRB) or whose outer CJC part (XCJC < 1)
//! sits at the outer base has one more local voltage: the base resistance's current, linear in the others.
//!
//! Each port's current is an expression ([`Ex`]) of its junction voltages. The same expression gives the reference
//! simulation here ([`DkModel::run`]), the Faust text, and, differentiated, the Jacobian of the Newton iteration of
//! both, so the Rust model and the program compute the same thing.
//!
//! The trapezoidal rule at sample period T turns `G z + C z' = B u + N q` into, with states `x` of the dimension of
//! the rank of C (volts for a capacitor):
//!
//! ```text
//! p = D x + E u + c0        v = p + F q(v)  (Newton)        q~ = q(v) - q_op
//! x' = A x + B u + C q~     y = G x + H u + K q~
//! ```
//!
//! Everything is a deviation from the operating point except the port voltages, which stay absolute (the exponentials
//! are evaluated where they are): the program starts at the operating point, with no start-up transient, its inputs are
//! the source voltages less their DC value, and its outputs have their DC value removed. The matrices depend on T, so
//! the program holds one set per sample rate and picks the nearest at init.
//!
//! The live controls (phase 3) are resistances: each pot is two branches `v = R i` with R from its taper, a resistor
//! with a slider one. Moving them changes the system matrix by a rank-r update, so by the Woodbury identity every matrix
//! is `X + K S L` with `S = dR (I - W dR)^-1` ([`Wb`]); the program computes S and the entries it reaches from the
//! sliders, at control rate, and [`DkModel::mats_at`] does the same arithmetic in Rust.

use crate::analysis::SimOptions;
use crate::circuit::Circuit;
use crate::devices::semi::{Bjt, Diode, Jfet};
use crate::diag::{codes, Diag};
use crate::math::CrMath as _;
use std::collections::HashMap;
use std::rc::Rc;

/// Sample rates written by default: the program picks the nearest at init.
pub const DEFAULT_SRS: &[f64] = &[44_100.0, 48_000.0, 88_200.0, 96_000.0];
/// Most Newton iterations per sample [`choose_iters`] gives.
pub const MAX_ITERS: usize = 32;
/// The relative RMS difference from the fully converged model that [`choose_iters`] accepts.
pub const ITERS_TOL: f64 = 1e-6;
/// An exponential's argument above which it continues as a straight line (no overflow while Newton overshoots).
const XL: f64 = 80.0;
/// The engine's gmin, in parallel with every junction.
pub(super) const GMIN: f64 = 1e-12;
/// Oversampling: taps of the interpolation and decimation filter per phase. The filter has `OS_TAPS * K + 1` taps at
/// K times the rate, so the program's latency is exactly `OS_TAPS` samples (half in each filter).
pub const OS_TAPS: usize = 24;
/// Most oversampling the export takes.
pub const MAX_OVERSAMPLE: usize = 16;
/// Kaiser window parameter of the oversampling filter (68 dB of stopband with `OS_TAPS` taps per phase).
const OS_BETA: f64 = 6.76;

/// The low-pass filter of K-times oversampling, at the high rate: a Kaiser-windowed sinc cut at the output rate's
/// Nyquist frequency, `OS_TAPS * K + 1` taps, symmetric. Each polyphase branch (the taps m = l K + r) sums to exactly
/// 1/K, so a constant input gives a constant at every sub-step and the DC gain is 1. At least 68 dB down from 0.59 of
/// the output rate on, flat within 0.004 dB to 0.41 of it (`tests/export_faust_dk.rs`).
pub fn os_filter(k: usize) -> Vec<f64> {
    let n = OS_TAPS * k + 1;
    let mid = (n - 1) as f64 / 2.0;
    let fc = 0.5 / k as f64;
    // the modified Bessel function I0, by its series
    let i0 = |x: f64| {
        let (mut s, mut t, mut j) = (1.0, 1.0, 1.0);
        while t > 1e-17 * s {
            t *= (x / (2.0 * j)) * (x / (2.0 * j));
            s += t;
            j += 1.0;
        }
        s
    };
    let mut h: Vec<f64> = (0..n)
        .map(|i| {
            let t = i as f64 - mid;
            // the sinc's zeros (every K taps from the middle) are exact zeros: branch 0 is then a plain delay
            let sinc = if t == 0.0 {
                2.0 * fc
            } else if (i as isize - mid as isize) % k as isize == 0 {
                0.0
            } else {
                (2.0 * std::f64::consts::PI * fc * t).cr_sin() / (std::f64::consts::PI * t)
            };
            let r = t / mid;
            sinc * i0(OS_BETA * (1.0 - r * r).max(0.0).sqrt()) / i0(OS_BETA)
        })
        .collect();
    for r in 0..k {
        let s: f64 = h.iter().skip(r).step_by(k).sum();
        for x in h.iter_mut().skip(r).step_by(k) {
            *x /= s * k as f64;
        }
    }
    // branches r and K - r are mirror images and get the same factor; copy each tap to its mirror so the rounding of
    // the two sums leaves the filter exactly symmetric (linear phase)
    for i in 0..n / 2 {
        h[n - 1 - i] = h[i];
    }
    h
}

// ---------------------------------------------------------------- expressions

/// A port model's expression in the junction voltages `V(i)`.
#[derive(Debug)]
pub enum Ex {
    C(f64),
    V(usize),
    Add(E, E),
    Mul(E, E),
    Div(E, E),
    Exp(E),
    /// natural logarithm
    Ln(E),
    Sqrt(E),
    /// BJT base-charge root. BjtModel::eval substitutes 1 for a nonpositive
    /// argument but retains the Newton slope of the raw argument divided by 2 times this root.
    QbSqrt(E),
    Tan(E),
    Max(E, E),
    /// the second where the first is >= 0, else the third
    Sel(E, E, E),
}
pub type E = Rc<Ex>;

pub(super) fn k(x: f64) -> E {
    Rc::new(Ex::C(x))
}
pub(super) fn var(i: usize) -> E {
    Rc::new(Ex::V(i))
}
fn cval(e: &E) -> Option<f64> {
    if let Ex::C(x) = **e {
        Some(x)
    } else {
        None
    }
}
fn add(a: E, b: E) -> E {
    match (cval(&a), cval(&b)) {
        (Some(x), Some(y)) => k(x + y),
        (Some(x), _) if x == 0.0 => b,
        (_, Some(y)) if y == 0.0 => a,
        _ => Rc::new(Ex::Add(a, b)),
    }
}
fn mul(a: E, b: E) -> E {
    match (cval(&a), cval(&b)) {
        (Some(x), Some(y)) => k(x * y),
        (Some(x), _) if x == 0.0 => k(0.0),
        (_, Some(y)) if y == 0.0 => k(0.0),
        (Some(x), _) if x == 1.0 => b,
        (_, Some(y)) if y == 1.0 => a,
        _ => Rc::new(Ex::Mul(a, b)),
    }
}
fn neg(a: E) -> E {
    mul(k(-1.0), a)
}
fn sub(a: E, b: E) -> E {
    add(a, neg(b))
}
fn div(a: E, b: E) -> E {
    match (cval(&a), cval(&b)) {
        (Some(x), Some(y)) => k(x / y),
        (Some(x), _) if x == 0.0 => k(0.0),
        (_, Some(y)) if y == 1.0 => a,
        _ => Rc::new(Ex::Div(a, b)),
    }
}
fn exp(a: E) -> E {
    Rc::new(Ex::Exp(a))
}
fn sqrt(a: E) -> E {
    Rc::new(Ex::Sqrt(a))
}
fn ln(a: E) -> E {
    Rc::new(Ex::Ln(a))
}
fn tan(a: E) -> E {
    Rc::new(Ex::Tan(a))
}
/// ln(1 + e^x), as `num::softplus` computes it (x itself above 30, e^x below -30).
fn softplus(x: E) -> E {
    sel(sub(x.clone(), k(30.0)), x.clone(), sel(sub(k(-30.0), x.clone()), exp(x.clone()), ln(add(k(1.0), exp(x)))))
}
/// The engine's smooth clamp `num::sclamp` of x into [lo, hi] with corner width w (w already at most (hi - lo) / 4).
fn sclamp(x: E, lo: f64, hi: f64, w: f64) -> E {
    if hi <= lo {
        return k(0.5 * (lo + hi));
    }
    // smax(x, lo, w), then smin(., hi, w)
    let a = sub(x.clone(), k(lo));
    let up = mul(k(0.5), add(add(x, k(lo)), sqrt(add(mul(a.clone(), a), k(w * w)))));
    let b = sub(up.clone(), k(hi));
    mul(k(0.5), sub(add(up, k(hi)), sqrt(add(mul(b.clone(), b), k(w * w)))))
}
fn max(a: E, b: E) -> E {
    Rc::new(Ex::Max(a, b))
}
fn sel(c: E, a: E, b: E) -> E {
    if let Some(x) = cval(&c) {
        return if x >= 0.0 { a } else { b };
    }
    if let (Some(x), Some(y)) = (cval(&a), cval(&b)) {
        if x == y {
            return a;
        }
    }
    Rc::new(Ex::Sel(c, a, b))
}
/// exp(x), continued as its tangent line above `XL`.
fn exl(x: E) -> E {
    let e = XL.cr_exp();
    sel(sub(k(XL), x.clone()), exp(x.clone()), mul(k(e), add(k(1.0 - XL), x)))
}
/// A junction: is (exp(v / vt) - 1).
fn junction(v: &E, is: f64, vt: f64) -> E {
    if is == 0.0 {
        return k(0.0);
    }
    mul(k(is), sub(exl(div(v.clone(), k(vt))), k(1.0)))
}
/// A junction as bjtload.c and jfetload.c compute it: is (exp(v / vt) - 1) from -3 vt up, and below it the reverse
/// cubic -is (1 + (3 vt / (e v))^3), which meets the exponential with its slope at -3 vt (`bjt::jdiode`,
/// `jfet::gate`). The cubic leaves -is more slowly than the exponential: with a germanium IS (tens of uA) the
/// difference is a sizeable part of the base current. The cubic's v is held at -3 vt or below, so the branch the
/// selection drops never divides by zero.
fn junction_rev(v: &E, is: f64, vt: f64) -> E {
    if is == 0.0 {
        return k(0.0);
    }
    let vr = neg(max(neg(v.clone()), k(3.0 * vt)));
    let a = div(k(3.0 * vt / std::f64::consts::E), vr);
    let cubic = mul(k(-is), add(k(1.0), mul(mul(a.clone(), a.clone()), a)));
    sel(add(v.clone(), k(3.0 * vt)), junction(v, is, vt), cubic)
}

/// The value of `e` at the voltages `v`.
pub fn eval(e: &Ex, v: &[f64]) -> f64 {
    match e {
        Ex::C(x) => *x,
        Ex::V(i) => v[*i],
        Ex::Add(a, b) => eval(a, v) + eval(b, v),
        Ex::Mul(a, b) => eval(a, v) * eval(b, v),
        Ex::Div(a, b) => eval(a, v) / eval(b, v),
        Ex::Exp(a) => eval(a, v).cr_exp(),
        Ex::Ln(a) => eval(a, v).cr_ln(),
        Ex::Sqrt(a) => eval(a, v).sqrt(),
        Ex::QbSqrt(a) => {
            let x = eval(a, v);
            if x <= 0.0 { 1.0 } else { x.sqrt() }
        }
        Ex::Tan(a) => eval(a, v).cr_tan(),
        Ex::Max(a, b) => eval(a, v).max(eval(b, v)),
        Ex::Sel(c, a, b) => {
            if eval(c, v) >= 0.0 {
                eval(a, v)
            } else {
                eval(b, v)
            }
        }
    }
}

/// d e / d V(j).
/// Whether `e` reads a variable.
pub fn depends(e: &Ex) -> bool {
    match e {
        Ex::C(_) => false,
        Ex::V(_) => true,
        Ex::Exp(a) | Ex::Ln(a) | Ex::Sqrt(a) | Ex::QbSqrt(a) | Ex::Tan(a) => depends(a),
        Ex::Add(a, b) | Ex::Mul(a, b) | Ex::Div(a, b) | Ex::Max(a, b) => depends(a) || depends(b),
        Ex::Sel(c, a, b) => depends(c) || depends(a) || depends(b),
    }
}

pub fn der(e: &E, j: usize) -> E {
    match &**e {
        Ex::C(_) => k(0.0),
        Ex::V(i) => k(if *i == j { 1.0 } else { 0.0 }),
        Ex::Add(a, b) => add(der(a, j), der(b, j)),
        Ex::Mul(a, b) => add(mul(der(a, j), b.clone()), mul(a.clone(), der(b, j))),
        Ex::Div(a, b) => {
            let (da, db) = (der(a, j), der(b, j));
            if cval(&db) == Some(0.0) {
                div(da, b.clone())
            } else {
                sub(div(da, b.clone()), div(mul(a.clone(), db), mul(b.clone(), b.clone())))
            }
        }
        Ex::Exp(a) => mul(e.clone(), der(a, j)),
        Ex::Ln(a) => div(der(a, j), a.clone()),
        Ex::Sqrt(a) | Ex::QbSqrt(a) => div(der(a, j), mul(k(2.0), e.clone())),
        Ex::Tan(a) => mul(add(k(1.0), mul(e.clone(), e.clone())), der(a, j)),
        Ex::Max(a, b) => sel(sub(a.clone(), b.clone()), der(a, j), der(b, j)),
        Ex::Sel(c, a, b) => sel(c.clone(), der(a, j), der(b, j)),
    }
}

/// Faust text of several expressions sharing one scope: the subexpressions used more than once get a name
/// (`t0`, `t1`, ...) in the returned definitions, the rest is written inline.
pub(super) fn faust_scope(exprs: &[E], names: &[String]) -> (Vec<String>, Vec<String>) {
    fn count(e: &E, seen: &mut HashMap<*const Ex, usize>) {
        let p = Rc::as_ptr(e);
        let n = seen.entry(p).or_insert(0);
        *n += 1;
        if *n > 1 {
            return;
        }
        match &**e {
            Ex::C(_) | Ex::V(_) => {}
            Ex::Add(a, b) | Ex::Mul(a, b) | Ex::Div(a, b) | Ex::Max(a, b) => {
                count(a, seen);
                count(b, seen);
            }
            Ex::Exp(a) | Ex::Ln(a) | Ex::Sqrt(a) | Ex::Tan(a) => count(a, seen),
            Ex::QbSqrt(a) => {
                // Both the comparison and the positive arm use the argument.
                count(a, seen);
                count(a, seen);
            }
            Ex::Sel(c, a, b) => {
                count(c, seen);
                count(a, seen);
                count(b, seen);
            }
        }
    }
    struct P<'a> {
        uses: HashMap<*const Ex, usize>,
        named: HashMap<*const Ex, String>,
        defs: Vec<String>,
        names: &'a [String],
    }
    impl P<'_> {
        fn text(&mut self, e: &E) -> String {
            let p = Rc::as_ptr(e);
            if let Some(n) = self.named.get(&p) {
                return n.clone();
            }
            let s = match &**e {
                Ex::C(x) => return if *x < 0.0 { format!("({})", super::fnum(*x)) } else { super::fnum(*x) },
                Ex::V(i) => return self.names[*i].clone(),
                Ex::Add(a, b) => {
                    // a + (-1 * b) reads better as a - b
                    if let Ex::Mul(m, bb) = &**b {
                        if cval(m) == Some(-1.0) {
                            let (x, y) = (self.text(a), self.text(bb));
                            return self.share(p, format!("({x} - {y})"));
                        }
                    }
                    format!("({} + {})", self.text(a), self.text(b))
                }
                Ex::Mul(a, b) => {
                    if cval(a) == Some(-1.0) {
                        format!("(0.0 - {})", self.text(b))
                    } else {
                        format!("({}*{})", self.text(a), self.text(b))
                    }
                }
                Ex::Div(a, b) => format!("({}/{})", self.text(a), self.text(b)),
                Ex::Exp(a) => format!("exp({})", self.text(a)),
                Ex::Ln(a) => format!("log({})", self.text(a)),
                Ex::QbSqrt(a) => {
                    let x = self.text(a);
                    format!("sqrt(select2({x} <= 0.0, {x}, 1.0))")
                }
                Ex::Sqrt(a) => format!("sqrt({})", self.text(a)),
                Ex::Tan(a) => format!("tan({})", self.text(a)),
                Ex::Max(a, b) => format!("max({}, {})", self.text(a), self.text(b)),
                Ex::Sel(c, a, b) => {
                    let (c, a, b) = (self.text(c), self.text(a), self.text(b));
                    format!("select2({c} >= 0.0, {b}, {a})")
                }
            };
            self.share(p, s)
        }
        fn share(&mut self, p: *const Ex, s: String) -> String {
            if self.uses.get(&p).copied().unwrap_or(0) > 1 {
                let n = format!("t{}", self.defs.len());
                self.defs.push(format!("{n} = {s};"));
                self.named.insert(p, n.clone());
                n
            } else {
                s
            }
        }
    }
    let mut uses = HashMap::new();
    for e in exprs {
        count(e, &mut uses);
    }
    let mut pr = P { uses, named: HashMap::new(), defs: Vec::new(), names };
    let outs = exprs.iter().map(|e| pr.text(e)).collect();
    (pr.defs, outs)
}

// ---------------------------------------------------------------- ports

/// How a Newton step on one port voltage is limited: as SPICE limits a junction voltage (ngspice DEVpnjlim, its
/// breakdown form for a diode with BV), or not at all (a multiplier input, which is smooth).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Lim {
    None,
    Pn { vt: f64, vcrit: f64 },
    PnBv { vt: f64, vcrit: f64, bv: f64, vtb: f64 },
    /// diodes both ways between the same nodes: the forward limiting of DEVpnjlim on either side of 0
    Sym { vt: f64, vcrit: f64 },
}

/// The forward part of DEVpnjlim.
fn pn_fwd(vn: f64, vo: f64, vt: f64, vcrit: f64) -> f64 {
    if vn > vcrit && (vn - vo).abs() > vt + vt {
        if vo > 0.0 {
            let arg = 1.0 + (vn - vo) / vt;
            if arg > 0.0 {
                vo + vt * arg.cr_ln()
            } else {
                vcrit
            }
        } else {
            vt * (vn / vt).cr_ln()
        }
    } else {
        vn
    }
}

impl Lim {
    fn pn(vt: f64, is: f64) -> Lim {
        if is > 0.0 {
            Lim::Pn { vt, vcrit: vt * (vt / (std::f64::consts::SQRT_2 * is)).cr_ln() }
        } else {
            Lim::None
        }
    }
    /// The limited new value of a port voltage that was `vo`.
    pub fn apply(self, vo: f64, vn: f64) -> f64 {
        use crate::num::pnjlim;
        match self {
            Lim::None => vn,
            Lim::Pn { vt, vcrit } => pnjlim(vn, vo, vt, vcrit).0,
            Lim::PnBv { vt, vcrit, bv, vtb } => {
                if vn < (0.0f64).min(-bv + 10.0 * vtb) {
                    -(pnjlim(-(vn + bv), -(vo + bv), vtb, vcrit).0 + bv)
                } else {
                    pnjlim(vn, vo, vt, vcrit).0
                }
            }
            Lim::Sym { vt, vcrit } => {
                if vn >= 0.0 {
                    pn_fwd(vn, vo, vt, vcrit)
                } else {
                    -pn_fwd(-vn, -vo, vt, vcrit)
                }
            }
        }
    }
}

enum Src {
    Diode(Box<Diode>),
    Bjt(Box<Bjt>),
    Jfet(Box<Jfet>),
    Mult,
    Opamp,
}

/// One nonlinear part of the circuit and its ports.
struct PDev {
    id: String,
    kind: &'static str,
    /// the parts behind it (several diodes merged into one port), with their orientation
    srcs: Vec<(Src, f64)>,
    /// the local voltages: v = sign (z[p] - z[n]); a BJT's third one, its base resistance's current, has p = n and so
    /// no terminal voltage (it is all its rs row)
    vpairs: Vec<(usize, usize, f64)>,
    /// the local currents, expressions of the local voltages
    q: Vec<E>,
    /// where each local current enters the MNA right-hand side: (unknown, coefficient)
    qto: Vec<Vec<(usize, f64)>>,
    /// junction voltages = terminal voltages - rs q (series resistances), nv x nq; a charge's column is the path of its
    /// current
    rs: Vec<Vec<f64>>,
    /// which local quantities are charges (coulombs, whose current the trapezoidal rule takes) rather than currents
    charge: Vec<bool>,
    /// the Newton step limit of each local voltage
    lims: Vec<Lim>,
    ignored: Vec<String>,
}

/// A port part's kind, or None.
fn port_kind(p: &crate::circuit::Part) -> Option<&'static str> {
    match p.kind.as_str() {
        "diode" | "led" => Some("diode"),
        "npn" | "pnp" if p.variant.as_deref() != Some("prebias") => Some("bjt"),
        "njf" | "pjf" => Some("jfet"),
        "mult" => Some("mult"),
        _ => None,
    }
}

/// Current along the pair (p, n) with polarity s: leaves p, enters n.
fn along(p: usize, n: usize, s: f64) -> Vec<(usize, f64)> {
    vec![(p, -s), (n, s)]
}

/// The depletion charge `d` at the junction voltage `v` ([`crate::devices::semi::DepQ`]). The power law's v is held
/// at FC pb or below, so the branch the selection drops never takes the logarithm of 0 or less.
fn depletion(v: &E, d: &crate::devices::semi::DepQ) -> E {
    if d.cz == 0.0 {
        return k(0.0);
    }
    let vl = neg(max(neg(v.clone()), k(-d.fcv)));
    let arg = sub(k(1.0), div(vl, k(d.pb)));
    let low = mul(k(d.pb * d.cz / (1.0 - d.m)), sub(k(1.0), exp(mul(k(1.0 - d.m), ln(arg)))));
    let sq = sub(mul(v.clone(), v.clone()), k(d.fcv * d.fcv));
    let high = add(k(d.cz * d.f1), mul(k(d.cz / d.f2), add(mul(k(d.f3), sub(v.clone(), k(d.fcv))), mul(k(d.m / (2.0 * d.pb)), sq))));
    sel(sub(v.clone(), k(d.fcv)), high, low)
}

/// A port part. With `fixed_caps` its charges are left out (the caller adds its capacitances at the operating point to
/// the linear network); otherwise each junction's charge is one more local quantity.
fn build_port(c: &Circuit, idx: usize, branch: &mut usize, lin: &mut Vec<(usize, usize, f64)>, fixed_caps: bool) -> PDev {
    let p = &c.parts[idx];
    let v0 = var(0);
    let v1 = var(1);
    match port_kind(p).unwrap() {
        "diode" => {
            let d = Diode::new(p, p.kind == "led");
            let m = d.dk();
            let mut q = add(junction(&v0, m.is, m.vte), mul(k(GMIN), v0.clone()));
            if let Some(bv) = m.bv {
                q = sub(q, mul(k(m.is), exl(div(neg(add(k(bv), v0.clone())), k(m.vtebrk)))));
            }
            let mut qs = vec![q.clone()];
            let mut rs = vec![m.rs];
            let mut charge = vec![false];
            if !fixed_caps && (m.tt != 0.0 || m.dep.cz != 0.0 || m.depsw.cz != 0.0) {
                // the charge sits at the junction, behind RS like the current
                qs.push(add(add(mul(k(m.tt), q), depletion(&v0, &m.dep)), depletion(&v0, &m.depsw)));
                rs.push(m.rs);
                charge.push(true);
            }
            PDev {
                id: p.id.clone(),
                kind: "diode",
                vpairs: vec![(m.a, m.k, 1.0)],
                qto: vec![along(m.a, m.k, 1.0); qs.len()],
                q: qs,
                rs: vec![rs],
                charge,
                lims: vec![match (Lim::pn(m.vte, m.is), m.bv) {
                    (Lim::Pn { vt, vcrit }, Some(bv)) => Lim::PnBv { vt, vcrit, bv, vtb: m.vtebrk },
                    (l, _) => l,
                }],
                ignored: m.ignored.iter().map(|s| s.to_string()).collect(),
                srcs: vec![(Src::Diode(Box::new(d)), 1.0)],
            }
        }
        "bjt" => {
            let t = Bjt::new(p);
            let m = t.dk();
            let s = if m.pnp { -1.0 } else { 1.0 };
            let ibe = junction_rev(&v0, m.is_be, m.vtf);
            let ibc = junction_rev(&v1, m.is_bc, m.vtr);
            let (ibe_q, ibc_q) = (ibe.clone(), ibc.clone());
            let ben = add(junction_rev(&v0, m.ise, m.vte), mul(k(GMIN), v0.clone()));
            let bcn = add(junction_rev(&v1, m.isc, m.vtc), mul(k(GMIN), v1.clone()));
            let q1 = div(k(1.0), sub(sub(k(1.0), mul(k(m.inv_vaf), v1.clone())), mul(k(m.inv_var), v0.clone())));
            let qb = if m.inv_ikf == 0.0 && m.inv_ikr == 0.0 {
                q1
            } else {
                let q2 = add(mul(k(m.inv_ikf), ibe.clone()), mul(k(m.inv_ikr), ibc.clone()));
                let arg = add(k(1.0), mul(k(4.0), q2));
                mul(div(q1, k(2.0)), add(k(1.0), Rc::new(Ex::QbSqrt(arg))))
            };
            let ic = sub(sub(div(sub(ibe.clone(), ibc.clone()), qb.clone()), div(ibc.clone(), k(m.br))), bcn.clone());
            let ib = add(add(add(div(ibe, k(m.bf)), ben), div(ibc, k(m.br))), bcn);
            // the base resistance: RB, or rbb(v) with RBM away from RB
            let rbase = if m.rb_var { rbb(&m, &ib, &qb) } else { k(m.rb) };
            // each local quantity: its expression, where its current enters the network, its column of rs (what it
            // takes from vb'e', from vb'c' and, as a third local voltage where there is one, the base resistance's
            // current, which it carries with the sign -1) and whether it is a charge
            let mut cols: Vec<(E, Vec<(usize, f64)>, [f64; 3], bool)> =
                vec![(add(ib.clone(), ic.clone()), along(m.b, m.e, s), [m.rb + m.re, m.rb, -1.0], false), (neg(ic), along(m.b, m.c, s), [m.rb, m.rb + m.rc, -1.0], false)];
            // the base resistance's current is a third local voltage (in amperes, with no terminal voltage) where the
            // charges need it: rbb then carries the inner charges' currents too, as the engine's gx does, and the
            // outer part of CJC sits between the outer base and the inner collector, vbx = vb'c' + rbb i
            let mut i_rb = false;
            if !fixed_caps {
                // bjtload.c's qbe: TF times the forward current, raised by XTF (with VTF and ITF) and divided by qb where
                // the junction conducts forward, plus the depletion charge
                let mut diff = ibe_q.clone();
                if m.tf != 0.0 {
                    let mut argtf = k(m.xtf);
                    if m.xtf != 0.0 {
                        if m.ovtf != 0.0 {
                            argtf = mul(argtf, exp(mul(v1.clone(), k(m.ovtf))));
                        }
                        if m.itf != 0.0 {
                            let tmp = div(ibe_q.clone(), add(ibe_q.clone(), k(m.itf)));
                            argtf = mul(argtf, mul(tmp.clone(), tmp));
                        }
                    }
                    // The engine applies XTF only for vbe > 0. At zero the charges agree but their slopes can differ.
                    diff = sel(neg(v0.clone()), diff, div(mul(ibe_q.clone(), add(k(1.0), argtf)), qb.clone()));
                }
                let qbe = add(mul(k(m.tf), diff), depletion(&v0, &m.be));
                let qbc = add(mul(k(m.tr), ibc_q.clone()), depletion(&v1, &m.bc));
                let inner = cval(&qbe) != Some(0.0) || cval(&qbc) != Some(0.0);
                // with RB = 0 the outer base is the inner one, and a fixed RB carries the inner charges' currents in rs
                i_rb = m.rb != 0.0 && ((m.rb_var && inner) || m.bx.cz != 0.0);
                let vbx = if i_rb { add(v1.clone(), mul(rbase.clone(), var(2))) } else { v1.clone() };
                // the charges' currents take the junction currents' paths; the outer part of CJC (XCJC < 1) runs from
                // the outer base, through RC only
                for (qq, to, col) in [
                    (qbe, along(m.b, m.e, s), [m.rb + m.re, m.rb, -1.0]),
                    (qbc, along(m.b, m.c, s), [m.rb, m.rb + m.rc, -1.0]),
                    (depletion(&vbx, &m.bx), along(m.b, m.c, s), [0.0, m.rc, 0.0]),
                ] {
                    if cval(&qq) != Some(0.0) {
                        cols.push((qq, to, col, true));
                    }
                }
            }
            if m.rb_var {
                // the base resistance is rbb(v) = rb + (rbb - rb): RB stays in rs, and (rbb - rb) times its current
                // (ib where no charge passes it) is one more quantity, a voltage both junctions lose, that enters no
                // node of the network
                let i = if i_rb { var(2) } else { ib.clone() };
                cols.push((mul(sub(rbase, k(m.rb)), i), Vec::new(), [1.0, 1.0, 0.0], false));
            }
            let mut vpairs = vec![(m.b, m.e, s), (m.b, m.c, s)];
            let mut lims = vec![Lim::pn(m.vtf, m.is_be), Lim::pn(m.vtr, m.is_bc)];
            if i_rb {
                vpairs.push((m.b, m.b, s));
                lims.push(Lim::None);
            }
            PDev {
                id: p.id.clone(),
                kind: "bjt",
                rs: (0..vpairs.len()).map(|i| cols.iter().map(|c| c.2[i]).collect()).collect(),
                vpairs,
                q: cols.iter().map(|c| c.0.clone()).collect(),
                qto: cols.iter().map(|c| c.1.clone()).collect(),
                charge: cols.iter().map(|c| c.3).collect(),
                lims,
                ignored: m.ignored.iter().map(|s| s.to_string()).collect(),
                srcs: vec![(Src::Bjt(Box::new(t)), 1.0)],
            }
        }
        "jfet" => {
            let t = Jfet::new(p);
            let m = t.dk();
            let s = if m.pjf { -1.0 } else { 1.0 };
            let igs = add(junction_rev(&v0, m.is, m.vtn), mul(k(GMIN), v0.clone()));
            let igd = add(junction_rev(&v1, m.is, m.vtn), mul(k(GMIN), v1.clone()));
            let id = jfet_id(&v0, &v1, &m);
            let mut q = vec![add(igs, id.clone()), sub(igd, id)];
            let mut qto = vec![along(m.g, m.s, s), along(m.g, m.d, s)];
            let mut rs = vec![vec![m.rs, 0.0], vec![0.0, m.rd]];
            let mut charge = vec![false, false];
            if !fixed_caps {
                for (qq, to, col) in [(depletion(&v0, &m.gs), along(m.g, m.s, s), [m.rs, 0.0]), (depletion(&v1, &m.gd), along(m.g, m.d, s), [0.0, m.rd])] {
                    if cval(&qq) != Some(0.0) {
                        q.push(qq);
                        qto.push(to);
                        rs[0].push(col[0]);
                        rs[1].push(col[1]);
                        charge.push(true);
                    }
                }
            }
            PDev {
                id: p.id.clone(),
                kind: "jfet",
                vpairs: vec![(m.g, m.s, s), (m.g, m.d, s)],
                q,
                qto,
                rs,
                charge,
                lims: vec![Lim::pn(m.vtn, m.is), Lim::pn(m.vtn, m.is)],
                ignored: Vec::new(),
                srcs: vec![(Src::Jfet(Box::new(t)), 1.0)],
            }
        }
        _ => {
            // W = (X1 - X2)(Y1 - Y2) / scale + Z: a voltage source from W to ground behind 1 ohm (the engine's)
            let pin = |name: &str| (0..p.nets.len()).find(|&i| crate::params::pin_name_of(p, i) == name).map(|i| p.nets[i]).unwrap_or(0);
            let (x1, x2, y1, y2, z, w) = (pin("x1"), pin("x2"), pin("y1"), pin("y2"), pin("z"), pin("w"));
            let br = *branch;
            *branch += 1;
            lin.push((w, br, 1.0));
            lin.push((br, w, 1.0));
            lin.push((br, z, -1.0));
            lin.push((br, br, -1.0));
            PDev {
                id: p.id.clone(),
                kind: "mult",
                vpairs: vec![(x1, x2, 1.0), (y1, y2, 1.0)],
                q: vec![div(mul(v0, v1), k(p.num("scale", 10.0)))],
                qto: vec![vec![(br, 1.0)]],
                rs: vec![vec![0.0], vec![0.0]],
                charge: vec![false],
                lims: vec![Lim::None, Lim::None],
                ignored: vec!["its output swing and bandwidth".into()],
                srcs: vec![(Src::Mult, 1.0)],
            }
        }
    }
}

/// The unknowns and operating point a rail-clipping op-amp port needs from the engine.
struct OpampNodes {
    /// the engine's pole node and second pole node
    ni: usize,
    ni2: Option<usize>,
    /// the rails at the operating point
    vpos: f64,
    vneg: f64,
}

/// An op-amp as a rail-clipping port, the engine's macro model (`devices::ics::Opamp::currents`) with a linear input
/// stage: the gain stage `gain (v+ - v-)` into the 1-ohm pole node and its capacitor, the second pole and the input
/// capacitors go into the linear network (`lin`, `linc`); the port voltages are the pole node (and the second pole
/// node), and its currents the anti-windup clamp at the pole node and the output stage `sclamp(pole) / rout` into the
/// output pin (whose `1 / rout` to ground is linear).
fn build_opamp(c: &Circuit, idx: usize, nd: &OpampNodes, lin: &mut Vec<(usize, usize, f64)>, linc: &mut Vec<(usize, usize, f64)>) -> PDev {
    let p = &c.parts[idx];
    let m = crate::devices::ics::Opamp::new(p).dk();
    let (inp, inn, out) = (p.nets[0], p.nets[1], p.nets[2]);
    let (vpos, vneg) = if m.rails_internal { (15.0, -15.0) } else { (nd.vpos, nd.vneg) };
    let ilim = m.ilim.max(1.05 * vpos.abs().max(vneg.abs()));
    let (hi, lo) = (vpos - m.rail_hi, vneg + m.rail_lo);
    let ni = nd.ni;
    // pole node: 1 ohm, the pole capacitor, and the gain stage's current gain (v+ - v-) into it
    lin.push((ni, ni, 1.0));
    lin.push((ni, inp, -m.gain));
    lin.push((ni, inn, m.gain));
    linc.push((ni, ni, m.cpole));
    let stage = match (m.fp2, nd.ni2) {
        (Some(fp2), Some(n2)) => {
            lin.push((n2, n2, 1.0));
            lin.push((n2, ni, -1.0));
            linc.push((n2, n2, 1.0 / (2.0 * std::f64::consts::PI * fp2)));
            Some(n2)
        }
        _ => None,
    };
    if m.cin > 0.0 {
        let vn = if m.rails_internal { 0 } else { p.nets[4] };
        for a in [inp, inn] {
            for (r, col, s) in [(a, a, 1.0), (vn, vn, 1.0), (a, vn, -1.0), (vn, a, -1.0)] {
                linc.push((r, col, s * m.cin));
            }
        }
    }
    let g = 1.0 / m.rout;
    lin.push((out, out, g));
    // the clamp: a soft limit 0.2 V beyond the output range, 10 mV knee (leaves the pole node)
    let s = 0.01;
    let v0 = var(0);
    let over = sub(mul(k(s), softplus(div(sub(v0.clone(), k(hi + 0.2)), k(s)))), mul(k(s), softplus(div(sub(k(lo - 0.2), v0.clone()), k(s)))));
    let clamp = mul(k(ilim / s), over);
    // the output stage: rounds into the swing limit over half the rail headroom, at most 2 % of the span
    let w = (0.5 * 0.5 * (m.rail_hi + m.rail_lo)).clamp(1e-3, 0.02 * (hi - lo).abs().max(0.1)).min(0.25 * (hi - lo));
    let vs = match stage {
        None => v0,
        Some(_) if m.z2 == 0.0 => var(1),
        // the zero beside the second pole: part of the first pole node passes it
        Some(_) => add(mul(k(m.z2), v0), mul(k(1.0 - m.z2), var(1))),
    };
    let drive = mul(k(g), sclamp(vs, lo, hi, w));
    let mut vpairs = vec![(ni, 0, 1.0)];
    if let Some(n2) = stage {
        vpairs.push((n2, 0, 1.0));
    }
    let nv = vpairs.len();
    let mut ignored = vec!["its slew rate".to_string()];
    if !m.rails_internal {
        ignored.push("its supply current (the rails are held at their operating point)".into());
    }
    if m.extras {
        ignored.push("its bias currents, CMRR, PSRR, input range and output current limit".into());
    }
    if m.sd {
        ignored.push("its shutdown pin".into());
    }
    PDev {
        id: p.id.clone(),
        kind: "opamp",
        vpairs,
        q: vec![clamp, drive],
        qto: vec![vec![(ni, -1.0)], vec![(out, 1.0)]],
        rs: vec![vec![0.0; 2]; nv],
        charge: vec![false; 2],
        lims: vec![Lim::None; nv],
        ignored,
        srcs: vec![(Src::Opamp, 1.0)],
    }
}

/// Diodes without series resistance between the same two nodes, either way round, become one port: its current is
/// the sum of theirs, and the Newton iteration has one unknown where it had several dependent ones.
fn merge_diodes(devs: Vec<PDev>) -> Vec<PDev> {
    let mut out: Vec<PDev> = Vec::new();
    for d in devs {
        let mergeable = |x: &PDev| x.kind == "diode" && x.rs[0][0] == 0.0;
        if mergeable(&d) {
            let (a, b, _) = d.vpairs[0];
            if let Some(m) = out.iter_mut().find(|x| mergeable(x) && (x.vpairs[0].0, x.vpairs[0].1) == (a, b) || mergeable(x) && (x.vpairs[0].0, x.vpairs[0].1) == (b, a)) {
                let o = if m.vpairs[0].0 == a { 1.0 } else { -1.0 };
                // q(v) = q_m(v) + o q_d(o v)
                let mut memo = HashMap::new();
                let qd = scale_var(&d.q[0], o, &mut memo);
                m.q[0] = add(m.q[0].clone(), mul(k(o), qd));
                // the charges add the same way
                if d.q.len() > 1 {
                    let qc = mul(k(o), scale_var(&d.q[1], o, &mut memo));
                    if m.q.len() > 1 {
                        m.q[1] = add(m.q[1].clone(), qc);
                    } else {
                        m.q.push(qc);
                        m.qto.push(m.qto[0].clone());
                        m.rs[0].push(0.0);
                        m.charge.push(true);
                    }
                }
                m.id = format!("{}+{}", m.id, d.id);
                m.ignored.extend(d.ignored);
                let lim = |l: Lim| match l {
                    Lim::Pn { vt, vcrit } | Lim::PnBv { vt, vcrit, .. } | Lim::Sym { vt, vcrit } => Some((vt, vcrit)),
                    Lim::None => None,
                };
                let both = m.srcs.iter().any(|x| x.1 != o) || o < 0.0;
                m.lims[0] = match (lim(m.lims[0]), lim(d.lims[0])) {
                    (Some((v1, c1)), Some((v2, c2))) => {
                        let (vt, vcrit) = (v1.min(v2), c1.min(c2));
                        if both {
                            Lim::Sym { vt, vcrit }
                        } else {
                            Lim::Pn { vt, vcrit }
                        }
                    }
                    (Some((vt, vcrit)), None) | (None, Some((vt, vcrit))) => Lim::Sym { vt, vcrit },
                    (None, None) => Lim::None,
                };
                m.srcs.extend(d.srcs.into_iter().map(|(s, _)| (s, o)));
                continue;
            }
        }
        out.push(d);
    }
    out
}

/// `e` with V(0) replaced by s V(0), keeping the sharing.
fn scale_var(e: &E, sc: f64, memo: &mut HashMap<*const Ex, E>) -> E {
    if sc == 1.0 {
        return e.clone();
    }
    let key = Rc::as_ptr(e);
    if let Some(x) = memo.get(&key) {
        return x.clone();
    }
    let mut s = |x: &E| scale_var(x, sc, memo);
    let r = match &**e {
        Ex::C(_) => e.clone(),
        Ex::V(_) => mul(k(sc), e.clone()),
        Ex::Add(a, b) => add(s(a), s(b)),
        Ex::Mul(a, b) => mul(s(a), s(b)),
        Ex::Div(a, b) => div(s(a), s(b)),
        Ex::Exp(a) => exp(s(a)),
        Ex::Ln(a) => ln(s(a)),
        Ex::Sqrt(a) => sqrt(s(a)),
        Ex::QbSqrt(a) => Rc::new(Ex::QbSqrt(s(a))),
        Ex::Tan(a) => tan(s(a)),
        Ex::Max(a, b) => max(s(a), s(b)),
        Ex::Sel(c, a, b) => sel(s(c), s(a), s(b)),
    };
    memo.insert(key, r.clone());
    r
}

/// The base resistance of bjtload.c in the base current `ib` and the base charge `qb`: with IRB,
/// `rbm + 3 (rb - rbm) (tan z - z) / (z tan^2 z)` with z from ib / IRB (held at 1e-9 or above), else
/// `rbm + (rb - rbm) / qb`, as the engine's `BjtModel::eval` computes gx.
fn rbb(m: &crate::devices::semi::BjtDk, ib: &E, qb: &E) -> E {
    let rbpi = m.rb - m.rbm;
    if m.irb == 0.0 {
        return add(k(m.rbm), div(k(rbpi), qb.clone()));
    }
    let a1 = max(div(ib.clone(), k(m.irb)), k(1e-9));
    let sq = sqrt(add(k(1.0), mul(k(14.59025), a1.clone())));
    let z = div(div(sub(sq, k(1.0)), k(2.4317)), sqrt(a1));
    let tz = tan(z.clone());
    add(k(m.rbm), div(mul(k(3.0 * rbpi), sub(tz.clone(), z.clone())), mul(z, mul(tz.clone(), tz))))
}

/// The drain current of jfetload.c (Sydney University form) in vgs = v0, vgd = v1.
fn jfet_id(v0: &E, v1: &E, m: &crate::devices::semi::JfetDk) -> E {
    let (b, bf, l, beta) = (k(m.b), m.bfac, m.lambda, m.beta);
    let vds = sub(v0.clone(), v1.clone());
    // normal mode, vds >= 0
    let vgst = sub(v0.clone(), k(m.vto));
    let betap = mul(k(beta), add(k(1.0), mul(k(l), vds.clone())));
    let apart = add(mul(k(2.0), b.clone()), mul(k(3.0 * bf), sub(vgst.clone(), vds.clone())));
    let lin = mul(betap.clone(), mul(vds.clone(), add(mul(vds.clone(), sub(mul(k(bf), vds.clone()), b.clone())), mul(vgst.clone(), apart))));
    let sat = mul(betap, mul(mul(vgst.clone(), vgst.clone()), add(b.clone(), mul(k(bf), vgst.clone()))));
    let normal = sel(neg(vgst.clone()), k(0.0), sel(sub(vgst.clone(), vds.clone()), lin, sat));
    // inverse mode, vds < 0
    let vgdt = sub(v1.clone(), k(m.vto));
    let betap = mul(k(beta), sub(k(1.0), mul(k(l), vds.clone())));
    let apart = add(mul(k(2.0), b.clone()), mul(k(3.0 * bf), add(vgdt.clone(), vds.clone())));
    let lin = mul(betap.clone(), mul(vds.clone(), add(mul(neg(vds.clone()), sub(mul(k(-bf), vds.clone()), b.clone())), mul(vgdt.clone(), apart))));
    let sat = neg(mul(betap, mul(mul(vgdt.clone(), vgdt.clone()), add(b, mul(k(bf), vgdt.clone())))));
    let inverse = sel(neg(vgdt.clone()), k(0.0), sel(add(vgdt, vds.clone()), lin, sat));
    sel(vds, normal, inverse)
}

impl PDev {
    fn nv(&self) -> usize {
        self.vpairs.len()
    }
    fn nq(&self) -> usize {
        self.q.len()
    }
    /// The junction voltages at the terminal voltages `vt`: vj + rs q(vj) = vt, by Newton.
    fn junction_op(&self, vt: &[f64]) -> Vec<f64> {
        let (nv, nq) = (self.nv(), self.nq());
        let jac: Vec<Vec<E>> = self.q.iter().map(|q| (0..nv).map(|j| der(q, j)).collect()).collect();
        let mut v = vt.to_vec();
        for _ in 0..200 {
            let q: Vec<f64> = self.q.iter().map(|e| eval(e, &v)).collect();
            let mut g = vec![0.0; nv];
            let mut jm = vec![vec![0.0; nv]; nv];
            for i in 0..nv {
                g[i] = v[i] - vt[i];
                jm[i][i] = 1.0;
                for a in (0..nq).filter(|&a| !self.charge[a]) {
                    g[i] += self.rs[i][a] * q[a];
                    for j in 0..nv {
                        jm[i][j] += self.rs[i][a] * eval(&jac[a][j], &v);
                    }
                }
            }
            let d = solve(jm, g);
            let m = d.iter().fold(0.0f64, |a, x| a.max(x.abs()));
            let s = if m > 0.05 { 0.05 / m } else { 1.0 };
            for i in 0..nv {
                v[i] -= s * d[i];
            }
            if m < 1e-13 {
                break;
            }
        }
        v
    }
    /// Capacitances to add across the terminals at the junction voltages `vj`: (p, n, C).
    fn caps(&self, vj: &[f64]) -> Vec<(usize, usize, f64)> {
        if self.srcs.len() > 1 || matches!(self.srcs[0].0, Src::Diode(_)) {
            let (a, b, _) = self.vpairs[0];
            return self
                .srcs
                .iter()
                .map(|(src, o)| match src {
                    Src::Diode(d) => (a, b, d.dk_cap(o * vj[0])),
                    _ => (a, b, 0.0),
                })
                .collect();
        }
        match &self.srcs[0].0 {
            Src::Diode(_) => unreachable!(),
            Src::Bjt(t) => {
                let (cbe, cbc) = t.dk_caps(vj[0], vj[1]);
                vec![(self.vpairs[0].0, self.vpairs[0].1, cbe), (self.vpairs[1].0, self.vpairs[1].1, cbc)]
            }
            Src::Jfet(t) => {
                let (cgs, cgd) = t.dk_caps(vj[0], vj[1]);
                vec![(self.vpairs[0].0, self.vpairs[0].1, cgs), (self.vpairs[1].0, self.vpairs[1].1, cgd)]
            }
            Src::Mult | Src::Opamp => Vec::new(),
        }
    }
}

// ---------------------------------------------------------------- dense linear algebra

type Mat = Vec<Vec<f64>>;

fn zeros(r: usize, c: usize) -> Mat {
    vec![vec![0.0; c]; r]
}

/// LU with partial pivoting of a square matrix (in place): the row order, or None when singular.
fn lu(a: &mut Mat) -> Option<Vec<usize>> {
    let n = a.len();
    let mut perm: Vec<usize> = (0..n).collect();
    let scale = a.iter().flatten().fold(0.0f64, |m, x| m.max(x.abs()));
    for c in 0..n {
        let p = (c..n).max_by(|&i, &j| a[i][c].abs().total_cmp(&a[j][c].abs()))?;
        if a[p][c].abs() <= 1e-300_f64.max(scale * 1e-18) {
            return None;
        }
        a.swap(c, p);
        perm.swap(c, p);
        for r in c + 1..n {
            let f = a[r][c] / a[c][c];
            if f != 0.0 {
                a[r][c] = f;
                for j in c + 1..n {
                    a[r][j] -= f * a[c][j];
                }
            } else {
                a[r][c] = 0.0;
            }
        }
    }
    Some(perm)
}

fn lu_solve(a: &Mat, perm: &[usize], b: &[f64]) -> Vec<f64> {
    let n = a.len();
    let mut x: Vec<f64> = perm.iter().map(|&p| b[p]).collect();
    for r in 0..n {
        for c in 0..r {
            x[r] -= a[r][c] * x[c];
        }
    }
    for r in (0..n).rev() {
        for c in r + 1..n {
            x[r] -= a[r][c] * x[c];
        }
        x[r] /= a[r][r];
    }
    x
}

/// Solve a small system by Gaussian elimination without pivoting: the same operations as the Faust program's.
fn solve(mut a: Mat, mut b: Vec<f64>) -> Vec<f64> {
    let n = b.len();
    for c in 0..n {
        for r in c + 1..n {
            let f = a[r][c] / a[c][c];
            for j in c + 1..n {
                a[r][j] -= f * a[c][j];
            }
            b[r] -= f * b[c];
        }
    }
    let mut x = vec![0.0; n];
    for r in (0..n).rev() {
        let mut s = b[r];
        for c in r + 1..n {
            s -= a[r][c] * x[c];
        }
        x[r] = s / a[r][r];
    }
    x
}

/// C = L R with R a set of independent rows of C, each scaled to a largest entry of 1, and L of full column rank.
fn rank_factor(cm: &Mat) -> (Mat, Mat) {
    let n = cm.len();
    let norm = |r: &[f64]| r.iter().map(|x| x * x).sum::<f64>().sqrt();
    let mut order: Vec<usize> = (0..n).filter(|&i| norm(&cm[i]) > 0.0).collect();
    order.sort_by(|&a, &b| norm(&cm[b]).total_cmp(&norm(&cm[a])).then(a.cmp(&b)));
    let mut basis: Vec<Vec<f64>> = Vec::new();
    let mut rows = Vec::new();
    for i in order {
        let mut r = cm[i].clone();
        let n0 = norm(&r);
        for _ in 0..2 {
            for b in &basis {
                let d: f64 = r.iter().zip(b).map(|(x, y)| x * y).sum();
                for (x, y) in r.iter_mut().zip(b) {
                    *x -= d * y;
                }
            }
        }
        let nr = norm(&r);
        if nr > 1e-9 * n0 {
            basis.push(r.iter().map(|x| x / nr).collect());
            rows.push(i);
        }
    }
    let rk = rows.len();
    let rm: Mat = rows
        .iter()
        .map(|&i| {
            let m = cm[i].iter().fold(0.0f64, |a, x| a.max(x.abs()));
            cm[i].iter().map(|x| x / m).collect()
        })
        .collect();
    // L = C R^T (R R^T)^-1
    let mut rrt = zeros(rk, rk);
    for a in 0..rk {
        for b in 0..rk {
            rrt[a][b] = (0..n).map(|j| rm[a][j] * rm[b][j]).sum();
        }
    }
    let mut l = zeros(n, rk);
    if rk > 0 {
        let perm = lu(&mut rrt).expect("independent rows");
        for i in 0..n {
            let crt: Vec<f64> = (0..rk).map(|a| (0..n).map(|j| cm[i][j] * rm[a][j]).sum()).collect();
            l[i] = lu_solve(&rrt, &perm, &crt);
        }
    }
    (l, rm)
}

fn matmul(a: &Mat, b: &Mat) -> Mat {
    let (n, m) = (a.len(), b.first().map_or(0, |r| r.len()));
    let mut c = zeros(n, m);
    for i in 0..n {
        for (kk, x) in a[i].iter().enumerate() {
            if *x != 0.0 {
                for j in 0..m {
                    c[i][j] += x * b[kk][j];
                }
            }
        }
    }
    c
}

/// A complex linear system, by Gaussian elimination with partial pivoting.
fn csolve(mut a: Vec<Vec<crate::num::C64>>, mut b: Vec<crate::num::C64>) -> Vec<crate::num::C64> {
    let n = b.len();
    for c in 0..n {
        let p = (c..n).max_by(|&i, &j| a[i][c].norm().total_cmp(&a[j][c].norm())).unwrap_or(c);
        a.swap(c, p);
        b.swap(c, p);
        for r in c + 1..n {
            let f = a[r][c] / a[c][c];
            for j in c..n {
                let t = a[c][j];
                a[r][j] -= f * t;
            }
            let t = b[c];
            b[r] -= f * t;
        }
    }
    let mut x = b.clone();
    for r in (0..n).rev() {
        let mut s = b[r];
        for c in r + 1..n {
            s -= a[r][c] * x[c];
        }
        x[r] = s / a[r][r];
    }
    x
}

fn matvec(a: &Mat, x: &[f64]) -> Vec<f64> {
    a.iter().map(|r| r.iter().zip(x).map(|(p, q)| p * q).sum()).collect()
}

// ---------------------------------------------------------------- the model

/// The DK matrices at one sample rate.
#[derive(Clone, Debug)]
pub struct DkMats {
    pub sr: f64,
    pub a: Mat,
    pub b: Mat,
    pub c: Mat,
    pub d: Mat,
    pub e: Mat,
    pub f: Mat,
    pub g: Mat,
    pub h: Mat,
    pub k: Mat,
    /// v = D x + E u + c0 + F q
    pub c0: Vec<f64>,
    /// constant terms of x' and y: 0 at the controls' values in the file, set by [`DkModel::mats_at`] elsewhere
    pub a0: Vec<f64>,
    pub g0: Vec<f64>,
    /// the Woodbury factors of the live controls, when there are some
    pub wb: Option<Wb>,
    /// the port table of the `table` solver
    pub table: Option<PortTable>,
}

/// The Woodbury factors of one sample rate. With dR the variable resistances less their value in the file and
/// S = dR (I - W dR)^-1 (r x r), the matrices at other control values are A + Kx S Lx, B + Kx S Lu, C + Kx S Lq,
/// D + Kv S Lx, E + Kv S Lu, F + Kv S Lq, G + Ky S Lx, H + Ky S Lu, K + Ky S Lq, and the constants c0 + Kv S l0,
/// a0 = Kx S i_op, g0 = Ky S i_op (i_op: the currents of the variable resistors at the operating point).
#[derive(Clone, Debug)]
pub struct Wb {
    /// the variable resistors' rows and columns of M^-1 (M = G + 2C/T with the resistors at their value in the file)
    pub w: Mat,
    /// R, Pv and Po times their columns of M^-1
    pub kx: Mat,
    pub kv: Mat,
    pub ky: Mat,
    /// their rows of M^-1 [4/T L | Bu | N]
    pub lx: Mat,
    pub lu: Mat,
    pub lq: Mat,
    /// i_op - Lq q_op
    pub l0: Vec<f64>,
}

/// A resistance a live control sets (two per pot, four per dual pot, one per resistor with a slider): a branch of
/// the network with v = R i, so a change of R is a rank-one change of the system matrix.
#[derive(Clone, Debug)]
pub struct VarRes {
    pub part: String,
    /// index into [`DkModel::controls`]
    pub control: usize,
    /// R less its value in the file, an expression of the control values `V(i)`
    pub dr: E,
    /// R at the control's value in the file (Ω)
    pub r0: f64,
    /// the nodes it joins and its branch unknown
    a: usize,
    b: usize,
    branch: usize,
}

/// One port part as the model lists it.
#[derive(Clone, Debug)]
pub struct DkPort {
    pub id: String,
    pub kind: &'static str,
    pub nv: usize,
    pub nq: usize,
    /// the diodes behind a diode port
    pub diodes: Vec<PortDiode>,
}

/// A diode behind a diode port, for the `omega` solver and the bound start: saturation current, N Vt at the device
/// temperature, breakdown voltage and NBV Vt, and its direction along the port (+1 or -1).
#[derive(Clone, Debug)]
pub struct PortDiode {
    pub id: String,
    pub is: f64,
    pub vte: f64,
    pub bv: Option<f64>,
    pub vtb: f64,
    pub o: f64,
}

/// How the program finds the port voltages each sample. The table and the omega function give a start, which
/// [`DkModel::iters`] Newton steps refine (0: none).
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Solver {
    /// Newton from the last sample's solution
    #[default]
    Newton,
    /// one port voltage read from a table of v(p), one per set ([`DkMats::table`])
    Table,
    /// one diode port given by the Wright omega function
    Omega(OmegaPort),
    /// Newton on one diode port from a bound on its voltage, inside a bracket of the answer that each step narrows
    /// ([`BoundPort`]): what `newton` takes where it applies ([`DkModel::use_bound`])
    Bound(BoundPort),
}

/// The start of the Newton steps on one diode port, from p alone. With R = -F the resistance the port sees (more with
/// the charges, whose F entries have the same sign), the answer v of `v + R i(v) = p` lies between 0 and p, and where
/// a path conducts for the sign s of p (a diode facing s, or one facing -s in breakdown), its current `IS exl((s v -
/// shift) / vt)` is at most `|p| / R` plus the current of every other path against s, at most the sum of the
/// saturation currents: so `s v <= shift + vt exl^-1(1 + (|p| / R + sum IS) / IS)`. The smallest of these bounds and
/// |p| is the start, and [0, start] the bracket. Where the port's current is convex for the sign of p (a diode, diodes
/// both ways that match), Newton from above descends to the answer without leaving the bracket, with no overflow and
/// no limiting, in a number of steps that does not grow with the drive; elsewhere a step that would leave the bracket
/// takes its middle.
#[derive(Clone, Debug, PartialEq)]
pub struct BoundPort {
    pub paths: Vec<BoundPath>,
    /// the saturation currents of the port's diodes, summed
    pub irev: f64,
}

/// A path that conducts along the port in direction `dir`: `is exl((dir v - shift) / vt)`.
#[derive(Clone, Debug, PartialEq)]
pub struct BoundPath {
    pub dir: f64,
    pub shift: f64,
    pub is: f64,
    pub vt: f64,
}

/// The inverse of `exl`, the exponential continued as its tangent above [`XL`]: the x of exl(x) = y, for y >= 1.
pub fn exl_inv(y: f64) -> f64 {
    let e = XL.cr_exp();
    if y > e {
        XL - 1.0 + y / e
    } else {
        y.cr_ln()
    }
}

impl BoundPort {
    /// The paths of a diode port's diodes: each forward, and in breakdown the other way.
    fn of(ds: &[PortDiode]) -> BoundPort {
        let mut paths = Vec::new();
        for d in ds.iter().filter(|d| d.is > 0.0) {
            paths.push(BoundPath { dir: d.o, shift: 0.0, is: d.is, vt: d.vte });
            if let Some(bv) = d.bv {
                paths.push(BoundPath { dir: -d.o, shift: bv, is: d.is, vt: d.vtb });
            }
        }
        BoundPort { paths, irev: ds.iter().map(|d| d.is).sum() }
    }

    /// The start for p and the port's F entry, and the bracket (lo, hi) of the answer. The program's `vst`, `lo0` and
    /// `hi0` compute the same.
    pub fn at(&self, p: f64, f: f64) -> (f64, f64, f64) {
        let r = -f;
        let ap = p.abs();
        let s = if p >= 0.0 { 1.0 } else { -1.0 };
        let b = self.paths.iter().filter(|x| x.dir == s).fold(ap, |m, x| m.min(x.shift + x.vt * exl_inv((1.0 + self.irev / x.is) + ap * (1.0 / x.is) / r)));
        if p >= 0.0 {
            (b, 0.0, b)
        } else {
            (-b, -b, 0.0)
        }
    }
}

/// A port voltage tabulated against p = D x + E u + c0 at evenly spaced points: point i is at p0 + i / idp.
#[derive(Clone, Debug, PartialEq)]
pub struct PortTable {
    pub p0: f64,
    pub idp: f64,
    pub v: Vec<f64>,
    /// the largest interpolation error, midway between the points (V)
    pub err: f64,
}

impl PortTable {
    /// Linear interpolation, extrapolated from the end segments; the program's `tv` reads the same.
    pub fn at(&self, p: f64) -> f64 {
        let s = (p - self.p0) * self.idp;
        let i = s.floor().clamp(0.0, (self.v.len() - 2) as f64);
        let fr = s - i;
        let i = i as usize;
        self.v[i] + fr * (self.v[i + 1] - self.v[i])
    }
}

/// The diodes of a diode port by direction, for the `omega` solver: (IS summed, N Vt) of the diodes along the port
/// and, when some face the other way, of those; `gmin` is the conductance across the port (GMIN per diode).
#[derive(Clone, Debug, PartialEq)]
pub struct OmegaPort {
    pub fwd: (f64, f64),
    pub rev: Option<(f64, f64)>,
    pub gmin: f64,
}

impl OmegaPort {
    /// The port voltage for p = D x + E u + c0 and the port's F entry (minus the resistance the port sees). With
    /// diodes one way it solves v = p + F q(v) exactly. With diodes both ways it takes the diodes that conduct for
    /// the sign of p and the saturation current of the others: an error of the order of F IS near 0.
    pub fn at(&self, p: f64, f: f64) -> f64 {
        let r = -f;
        let g = 1.0 + r * self.gmin;
        let one = |p: f64, (is, a): (f64, f64), other: f64| {
            let pp = p + r * (is - other);
            pp / g - a * omega((r * is / (g * a)).cr_ln() + pp / (g * a))
        };
        match self.rev {
            None => one(p, self.fwd, 0.0),
            Some(rv) => {
                if p >= 0.0 {
                    one(p, self.fwd, rv.0)
                } else {
                    -one(-p, rv, self.fwd.0)
                }
            }
        }
    }
}

/// The coefficients of the cubic start of [`omega`] (D'Angelo, Gabrielli and Turchet, DAFx 2019).
const OMEGA_C: [f64; 6] = [-3.34145955276862, 8.0, -1.3142931498778e-3, 4.775931364975583e-2, 3.631952663804445e-1, 6.313183464296682e-1];

/// The Wright omega function, the w of w + ln w = x: a piecewise cubic start and one Newton step, then two steps of
/// order 4 (Fritsch, Shafer and Crowley), as `wdmodels.lib` computes it. The program's `omega` computes the same.
pub fn omega(x: f64) -> f64 {
    let [x1, x2, a, b, c, d] = OMEGA_C;
    let y = if x < x1 {
        0.0
    } else if x < x2 {
        d + x * (c + x * (b + x * a))
    } else {
        x - x.max(1e-10).cr_ln()
    };
    let w0 = y - (y - (x - y).cr_exp()) / (y + 1.0);
    if x < -37.0 {
        return w0;
    }
    let refine = |w: f64| {
        let r = x - w - w.cr_ln();
        let q = 2.0 * (1.0 + w) * (1.0 + w + 2.0 * r / 3.0);
        w * (1.0 + r * (q - r) / ((1.0 + w) * (q - 2.0 * r)))
    };
    refine(refine(w0))
}

/// The program's `omega`, the Wright omega function as [`omega`] computes it.
pub(super) fn write_omega(t: &mut String) {
    let [x1, x2, a, b, c, d] = OMEGA_C.map(super::fnum);
    wln!(t, "// the Wright omega function, the w of w + log(w) = x: a cubic start and a Newton step, then two steps of");
    wln!(t, "// order 4 (as wdmodels.lib)");
    wln!(t, "omega(x) = select2(x < -37.0, w0 : rf : rf, w0)");
    wln!(t, "with {{");
    wln!(t, "    y = select2(x < {x1}, select2(x < {x2}, x - log(max(x, 1e-10)), {d} + x*({c} + x*({b} - x*{}))), 0.0);", a.trim_start_matches('-'));
    wln!(t, "    w0 = y - (y - exp(x - y))/(y + 1.0);");
    wln!(t, "    rf(w) = w*(1.0 + r*(q - r)/((1.0 + w)*(q - 2.0*r)))");
    wln!(t, "    with {{");
    wln!(t, "        r = x - w - log(w);");
    wln!(t, "        q = 2.0*(1.0 + w)*(1.0 + w + 2.0*r/3.0);");
    wln!(t, "    }};");
    wln!(t, "}};");
    wln!(t);
}

/// Most points of a port table, and the interpolation error (V) below which fewer will do: close enough for one
/// Newton step to land within [`ITERS_TOL`] (a step squares the error, in units of N Vt).
pub const TABLE_MAX: usize = 1024;
pub const TABLE_TOL: f64 = 1e-3;
/// A diode alone in its direction whose breakdown is below this (V) is refused by the `omega` solver.
pub const OMEGA_BV: f64 = 30.0;

/// A circuit in DK form: matrices per sample rate, port currents and their Jacobian, operating point.
#[derive(Clone, Debug)]
pub struct DkModel {
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    pub nx: usize,
    pub nv: usize,
    pub nq: usize,
    pub sets: Vec<DkMats>,
    /// port currents, expressions of the port voltages
    pub q: Vec<E>,
    /// d q / d v, nq x nv
    pub jq: Vec<Vec<E>>,
    /// the Newton step limit of each port voltage
    pub lims: Vec<Lim>,
    pub v_op: Vec<f64>,
    pub q_op: Vec<f64>,
    /// DC value of each output, removed from the program's output
    pub y_op: Vec<f64>,
    /// DC value of each input source, removed from the program's input
    pub u_op: Vec<f64>,
    /// Newton iterations per sample
    pub iters: usize,
    /// how `iters` was chosen, for the header
    pub iters_why: String,
    pub ports: Vec<DkPort>,
    /// parts in the linear network that are nonlinear (linearized at the operating point)
    pub linearized: Vec<String>,
    /// model features the ports leave out, "D1: ISR"
    pub ignored: Vec<String>,
    /// port parts whose junction capacitances are fixed at their operating-point value (the table and omega solvers)
    pub fixed_caps: Vec<String>,
    /// nodes only ports touch, held by gmin to ground
    pub gmin_nodes: Vec<String>,
    /// the live controls, sliders of the program
    pub controls: Vec<super::Control>,
    /// the resistances they set
    pub vres: Vec<VarRes>,
    /// S = dR (I - W dR)^-1, row by row, in V(a) = dR_a and V(r + a r + b) = W_ab
    pub s: Vec<E>,
    /// currents of the variable resistors at the operating point
    pub i_op: Vec<f64>,
    /// oversampling: the sets' rates are `os` times the program's, and each output sample runs `os` sub-steps between
    /// the filters of [`os_filter`] (1: none)
    pub os: usize,
    pub solver: Solver,
}

fn bad(m: impl Into<String>, fix: impl Into<String>) -> Vec<Diag> {
    vec![Diag::error(codes::E_PARAM, m.into(), fix.into())]
}

/// Build the DK model of `c` from inputs to outputs (already checked by the caller), at the sample rates `srs`.
/// With `rails`, the op-amps are rail-clipping ports ([`build_opamp`]) instead of their linearized macro model. With
/// `fixed_caps`, the ports' junction capacitances are linear capacitors at their operating-point value (the one-voltage
/// solvers need it); otherwise their charges follow the bias.
#[allow(clippy::too_many_arguments)]
pub fn build(c: &Circuit, inputs: &[String], outputs: &[String], srs: &[f64], iters: usize, controls: &[super::Control], rails: bool, fixed_caps: bool) -> Result<DkModel, Vec<Diag>> {
    let so = SimOptions::for_circuit(c);
    let mut eng = crate::analysis::engine_for(c, &so)?;
    eng.op().map_err(|d| vec![d])?;
    let n = eng.n_unknowns();
    let x_eng = eng.x.clone();
    let pat = eng.pattern().clone();

    // ports
    let mut branch = n + 1;
    let mut extra = Vec::new();
    let mut extra_c = Vec::new();
    let mut devs = Vec::new();
    let mut is_port = vec![false; c.parts.len()];
    for (i, p) in c.parts.iter().enumerate() {
        if port_kind(p).is_some() {
            is_port[i] = true;
            devs.push(build_port(c, i, &mut branch, &mut extra, fixed_caps));
        } else if rails && p.kind == "opamp" {
            let node = |what: &str| (0..eng.unk.len()).find(|&i| eng.unk_name(i) == format!("{} internal node {what}", p.id).as_str());
            let Some(ni) = node("pole") else {
                return Err(bad(format!("{} has no pole node in the engine.", p.id), "Report it: the op-amp model changed."));
            };
            let rail = |j: usize| p.nets.get(j).map_or(0.0, |&nn| x_eng[nn]);
            let nd = OpampNodes { ni, ni2: node("pole2"), vpos: rail(3), vneg: rail(4) };
            is_port[i] = true;
            devs.push(build_opamp(c, i, &nd, &mut extra, &mut extra_c));
        }
    }
    let devs = merge_diodes(devs);
    // the resistances of the live controls: a branch each, at their value in the file
    let mut vres = Vec::new();
    let mut is_var = vec![false; c.parts.len()];
    let cvals: Vec<f64> = controls.iter().map(|ct| ct.value).collect();
    for (ci, ct) in controls.iter().enumerate() {
        let pi = c.part_index(&ct.part).ok_or_else(|| bad(format!("There is no part {} in the circuit.", ct.part), "Name a control by its part id."))?;
        is_var[pi] = true;
        for (a, b, e) in var_resistors(&c.parts[pi], var(ci)) {
            let r0 = eval(&e, &cvals);
            vres.push(VarRes { part: ct.part.clone(), control: ci, dr: sub(e, k(r0)), r0, a, b, branch });
            branch += 1;
        }
    }
    let nt = branch - 1;
    let mut x_op = x_eng.clone();
    x_op.resize(nt + 1, 0.0);

    // operating point of each port, from the engine's node voltages
    let mut v_op = Vec::new();
    let mut q_op = Vec::new();
    let mut caps = Vec::new();
    let mut has_caps = Vec::new();
    for d in &devs {
        let vt: Vec<f64> = d.vpairs.iter().map(|&(a, b, s)| s * (x_op[a] - x_op[b])).collect();
        let vj = d.junction_op(&vt);
        q_op.extend(d.q.iter().map(|e| eval(e, &vj)));
        let cs = if fixed_caps { d.caps(&vj) } else { Vec::new() };
        has_caps.push(cs.iter().any(|x| x.2 != 0.0));
        caps.extend(cs);
        v_op.extend(vj);
    }

    // linear network
    let mut gm = zeros(nt + 1, nt + 1);
    let mut cm = zeros(nt + 1, nt + 1);
    let mut linearized = Vec::new();
    for (i, p) in c.parts.iter().enumerate() {
        if is_port[i] || is_var[i] {
            continue;
        }
        if !crate::devices::part_is_linear(p) && !matches!(p.kind.as_str(), "probe" | "label") && !super::LINEAR_EXT.contains(&p.kind.as_str()) {
            linearized.push(p.id.clone());
        }
        let (g, cc) = eng.linearize_device(i);
        for h in 1..pat.pos.len().min(g.len()) {
            let (r, col) = pat.pos[h];
            gm[r][col] += g[h];
            cm[r][col] += cc[h];
        }
    }
    for &(r, col, v) in &extra {
        if r != 0 && col != 0 {
            gm[r][col] += v;
        }
    }
    for &(r, col, v) in &extra_c {
        if r != 0 && col != 0 {
            cm[r][col] += v;
        }
    }
    // a variable resistor: its current leaves a and enters b, and V(a) - V(b) - R i = 0
    for v in &vres {
        for (node, s) in [(v.a, 1.0), (v.b, -1.0)] {
            if node != 0 {
                gm[node][v.branch] += s;
                gm[v.branch][node] += s;
            }
        }
        gm[v.branch][v.branch] -= v.r0;
    }
    let i_op: Vec<f64> = vres.iter().map(|v| (x_op[v.a] - x_op[v.b]) / v.r0).collect();
    for &(a, b, cv) in &caps {
        if cv != 0.0 {
            for (r, col, s) in [(a, a, 1.0), (b, b, 1.0), (a, b, -1.0), (b, a, -1.0)] {
                if r != 0 && col != 0 {
                    cm[r][col] += s * cv;
                }
            }
        }
    }
    // unknowns nothing touches any more (a port part's internal nodes) are pinned to 0; a node only ports touch gets gmin
    let mut touched = vec![false; nt + 1];
    for d in &devs {
        for &(a, b, _) in &d.vpairs {
            touched[a] = true;
            touched[b] = true;
        }
        for col in &d.qto {
            for &(u, _) in col {
                touched[u] = true;
            }
        }
    }
    let mut gmin_nodes: Vec<String> = Vec::new();
    for i in 1..=nt {
        let empty = (1..=nt).all(|j| gm[i][j] == 0.0 && cm[i][j] == 0.0 && gm[j][i] == 0.0 && cm[j][i] == 0.0);
        if empty {
            if touched[i] {
                gm[i][i] = GMIN;
                gmin_nodes.push(eng.unk_name(i).into_owned());
            } else {
                gm[i][i] = 1.0;
            }
        }
    }

    // inputs, port currents, port voltages, outputs (unknown i is column i - 1)
    let nu = inputs.len();
    let mut bu = zeros(nt, nu);
    let mut u_op = Vec::new();
    for (j, id) in inputs.iter().enumerate() {
        let si = c.part_index(id).ok_or_else(|| bad(format!("There is no source {id} in the circuit."), "Name the input source by its id."))?;
        let Some(br) = eng.devs[si].branch() else {
            return Err(bad(format!("{id} has an internal resistance: the dk method takes ideal voltage sources as inputs."), "Set its internal resistance to 0, or drive the input with a vsin."));
        };
        bu[br - 1][j] = 1.0;
        let (pa, pb) = (c.parts[si].nets[0], c.parts[si].nets[1]);
        u_op.push(x_op[pa] - x_op[pb]);
    }
    let nv: usize = devs.iter().map(|d| d.nv()).sum();
    let nq: usize = devs.iter().map(|d| d.nq()).sum();
    let mut nmat = zeros(nt, nq);
    let mut pv = zeros(nv, nt);
    let mut rs = zeros(nv, nq);
    let mut qcharge = vec![false; nq];
    let mut q = Vec::new();
    let mut lims = Vec::new();
    let mut ports = Vec::new();
    let mut ignored = Vec::new();
    let mut fixed_caps = Vec::new();
    let (mut ov, mut oq) = (0, 0);
    for (di, d) in devs.iter().enumerate() {
        for (a, col) in d.qto.iter().enumerate() {
            for &(u, s) in col {
                if u != 0 {
                    nmat[u - 1][oq + a] += s;
                }
            }
        }
        for (i, &(a, b, s)) in d.vpairs.iter().enumerate() {
            if a != 0 {
                pv[ov + i][a - 1] += s;
            }
            if b != 0 {
                pv[ov + i][b - 1] -= s;
            }
            for a2 in 0..d.nq() {
                rs[ov + i][oq + a2] = d.rs[i][a2];
                qcharge[oq + a2] = d.charge[a2];
            }
        }
        // shift the local voltage indices to the global ones
        lims.extend(d.lims.iter().copied());
        let mut memo = HashMap::new();
        q.extend(d.q.iter().map(|e| shift(e, ov, &mut memo)));
        let ids: Vec<&str> = d.id.split('+').collect();
        let diodes = d
            .srcs
            .iter()
            .enumerate()
            .filter_map(|(i, (s, o))| match s {
                Src::Diode(x) => {
                    let m = x.dk();
                    Some(PortDiode { id: ids.get(i).unwrap_or(&"").to_string(), is: m.is, vte: m.vte, bv: m.bv, vtb: m.vtebrk, o: *o })
                }
                _ => None,
            })
            .collect();
        ports.push(DkPort { id: d.id.clone(), kind: d.kind, nv: d.nv(), nq: d.nq(), diodes });
        ignored.extend(d.ignored.iter().map(|s| format!("{}: {s}", d.id)));
        if has_caps[di] {
            fixed_caps.push(d.id.clone());
        }
        ov += d.nv();
        oq += d.nq();
    }
    let ny = outputs.len();
    let mut po = zeros(ny, nt);
    let mut y_op = Vec::new();
    for (o, out) in outputs.iter().enumerate() {
        let (on, oref) = crate::noise::split_output_in(c, out);
        let a = crate::noise::net_index(c, &on).ok_or_else(|| bad(format!("There is no net {on} in the circuit."), "Name a labelled net or a probe."))?;
        let b = match &oref {
            Some(r) => crate::noise::net_index(c, r).ok_or_else(|| bad(format!("There is no net {r} in the circuit."), "Name a labelled net, or leave the reference out."))?,
            None => 0,
        };
        if a != 0 {
            po[o][a - 1] += 1.0;
        }
        if b != 0 {
            po[o][b - 1] -= 1.0;
        }
        y_op.push(x_op[a] - x_op[b]);
    }
    let jq: Vec<Vec<E>> = q.iter().map(|e| (0..nv).map(|j| der(e, j)).collect()).collect();

    // drop the ground row and column
    let g0: Mat = (1..=nt).map(|i| gm[i][1..].to_vec()).collect();
    let c0m: Mat = (1..=nt).map(|i| cm[i][1..].to_vec()).collect();
    // the states: the linear capacitors' (x = R z - x', from C = L R) and one per charge (y = Q~ - y'): the
    // trapezoidal rule's history of the charge is 4/T y, and the charge's current at the step 2/T Q~ - 4/T y'
    let (l, r) = rank_factor(&c0m);
    let nl = r.len();
    let chq: Vec<usize> = (0..nq).filter(|&a| qcharge[a]).collect();
    let nx = nl + chq.len();
    let mut rext = r.clone();
    rext.extend((0..chq.len()).map(|_| vec![0.0; nt]));
    let mut sets = Vec::new();
    for &sr in srs {
        let t = 1.0 / sr;
        let mut m: Mat = g0.clone();
        for i in 0..nt {
            for j in 0..nt {
                m[i][j] += 2.0 / t * c0m[i][j];
            }
        }
        let Some(perm) = lu(&mut m) else {
            return Err(bad(
                "The circuit's matrix is singular at the sample rate: a node nothing sets, or a loop of voltage sources.".to_string(),
                "Check the circuit with Simulate first.",
            ));
        };
        // Z = M^-1 [4/T L | Bu | N]
        let ncol = nx + nu + nq;
        let mut rhs = zeros(nt, ncol);
        for i in 0..nt {
            for a in 0..nl {
                rhs[i][a] = 4.0 / t * l[i][a];
            }
            for (cc, &a) in chq.iter().enumerate() {
                rhs[i][nl + cc] = -4.0 / t * nmat[i][a];
            }
            for j in 0..nu {
                rhs[i][nx + j] = bu[i][j];
            }
            for a in 0..nq {
                rhs[i][nx + nu + a] = if qcharge[a] { 2.0 / t * nmat[i][a] } else { nmat[i][a] };
            }
        }
        let mut z = zeros(nt, ncol);
        for col in 0..ncol {
            let b: Vec<f64> = (0..nt).map(|i| rhs[i][col]).collect();
            let s = lu_solve(&m, &perm, &b);
            for i in 0..nt {
                z[i][col] = s[i];
            }
        }
        let split = |mm: &Mat| -> (Mat, Mat, Mat) {
            let xs = mm.iter().map(|row| row[..nx].to_vec()).collect();
            let us = mm.iter().map(|row| row[nx..nx + nu].to_vec()).collect();
            let qs = mm.iter().map(|row| row[nx + nu..].to_vec()).collect();
            (xs, us, qs)
        };
        let (a, b, cq) = split(&matmul(&rext, &z));
        let mut a = a;
        for (i, row) in a.iter_mut().enumerate() {
            row[i] -= 1.0;
        }
        let mut cq = cq;
        for (cc, &qa) in chq.iter().enumerate() {
            cq[nl + cc][qa] += 1.0;
        }
        let (d, e, f) = split(&matmul(&pv, &z));
        let mut f = f;
        for i in 0..nv {
            for j in 0..nq {
                f[i][j] -= if qcharge[j] { 2.0 / t * rs[i][j] } else { rs[i][j] };
            }
        }
        // a charge's current through the series resistances: its history part
        let mut d = d;
        for (cc, &qa) in chq.iter().enumerate() {
            for i in 0..nv {
                d[i][nl + cc] += 4.0 / t * rs[i][qa];
            }
        }
        let (g, h, kk) = split(&matmul(&po, &z));
        let fq = matvec(&f, &q_op);
        let c0 = (0..nv).map(|i| v_op[i] - fq[i]).collect();
        let wb = if vres.is_empty() {
            None
        } else {
            // M^-1 F: the columns of the variable resistors' branches
            let nr = vres.len();
            let cols: Vec<Vec<f64>> = vres
                .iter()
                .map(|v| {
                    let mut e = vec![0.0; nt];
                    e[v.branch - 1] = 1.0;
                    lu_solve(&m, &perm, &e)
                })
                .collect();
            let mf: Mat = (0..nt).map(|i| (0..nr).map(|a| cols[a][i]).collect()).collect();
            let w: Mat = (0..nr).map(|a| (0..nr).map(|b| cols[b][vres[a].branch - 1]).collect()).collect();
            let rows: Mat = vres.iter().map(|v| z[v.branch - 1].clone()).collect();
            let (lx, lu, lq) = split(&rows);
            let l0 = (0..nr).map(|a| i_op[a] - dot(&lq[a], &q_op)).collect();
            Some(Wb { w, kx: matmul(&rext, &mf), kv: matmul(&pv, &mf), ky: matmul(&po, &mf), lx, lu, lq, l0 })
        };
        sets.push(DkMats { sr, a, b, c: cq, d, e, f, g, h, k: kk, c0, a0: vec![0.0; nx], g0: vec![0.0; ny], wb, table: None });
    }
    // S, with the W entries that are the same at every rate as constants
    let nr = vres.len();
    let s = s_exprs(nr, &|a, b| {
        let w0 = sets[0].wb.as_ref().map_or(0.0, |w| w.w[a][b]);
        sets.iter().all(|st| st.wb.as_ref().is_some_and(|w| w.w[a][b] == w0)).then_some(w0)
    });
    Ok(DkModel {
        gmin_nodes,
        inputs: inputs.to_vec(),
        outputs: outputs.to_vec(),
        nx,
        nv,
        nq,
        sets,
        q,
        jq,
        lims,
        v_op,
        q_op,
        y_op,
        u_op,
        iters,
        iters_why: String::new(),
        ports,
        linearized,
        ignored,
        fixed_caps,
        controls: controls.to_vec(),
        vres,
        s,
        i_op,
        os: 1,
        solver: Solver::Newton,
    })
}

/// The resistances a live control sets, as (node a, node b, R): expressions of the control's value `x`, the same as the
/// engine's (`devices::passive::pot_split`, `devices::ext::analog::Resistors`, `devices::passive::Res`).
pub(super) fn var_resistors(p: &crate::circuit::Part, x: E) -> Vec<(usize, usize, E)> {
    // (10^(2 x) - 1) / 99
    let log = |x: E| div(sub(exp(mul(k(2.0 * std::f64::consts::LN_10), x)), k(1.0)), k(99.0));
    let n = &p.nets;
    match p.kind.as_str() {
        "pot" => {
            let r = p.num("r", 1e4);
            let r_end = p.num("r_end", 0.005 * r).max(0.0);
            let f = match p.variant.as_deref() {
                Some("log") => log(x),
                Some("rlog") => sub(k(1.0), log(sub(k(1.0), x))),
                _ => x,
            };
            vec![(n[0], n[2], max(add(mul(k(r), f.clone()), k(r_end)), k(1e-3))), (n[2], n[1], max(add(mul(k(r), sub(k(1.0), f)), k(r_end)), k(1e-3)))]
        }
        "pot_dual" => {
            let r = p.num("r", 10e3);
            let r_end = p.num("r_end", 0.005 * r);
            let f = if p.variant.as_deref() == Some("log") { log(x) } else { x };
            let ra = add(mul(k(r), f.clone()), k(r_end));
            let rb = add(mul(k(r), sub(k(1.0), f)), k(r_end));
            vec![(n[0], n[2], ra.clone()), (n[2], n[1], rb.clone()), (n[3], n[5], ra), (n[5], n[4], rb)]
        }
        "res" => vec![(n[0], n[1], max(x, k(1e-9)))],
        _ => Vec::new(),
    }
}

/// S = dR (I - W dR)^-1 by Gauss-Jordan elimination without pivoting, in V(a) = dR_a and V(r + a r + b) = W_ab (`wc`
/// gives the W entries that are constants). A pivot is the determinant of the circuit with some of the resistors moved
/// over its determinant with them at their value in the file, so none is 0 while every setting of the controls has a
/// solution.
fn s_exprs(r: usize, wc: &dyn Fn(usize, usize) -> Option<f64>) -> Vec<E> {
    let w = |a: usize, b: usize| wc(a, b).map(k).unwrap_or_else(|| var(r + a * r + b));
    let id = |a: usize, b: usize| k(if a == b { 1.0 } else { 0.0 });
    let mut m: Vec<Vec<E>> = (0..r).map(|a| (0..r).map(|b| sub(id(a, b), mul(w(a, b), var(b)))).collect()).collect();
    let mut inv: Vec<Vec<E>> = (0..r).map(|a| (0..r).map(|b| id(a, b)).collect()).collect();
    for c in 0..r {
        let p = m[c][c].clone();
        for j in c + 1..r {
            m[c][j] = div(m[c][j].clone(), p.clone());
        }
        for j in 0..r {
            inv[c][j] = div(inv[c][j].clone(), p.clone());
        }
        for row in 0..r {
            let f = m[row][c].clone();
            if row == c || cval(&f) == Some(0.0) {
                continue;
            }
            for j in c + 1..r {
                m[row][j] = sub(m[row][j].clone(), mul(f.clone(), m[c][j].clone()));
            }
            for j in 0..r {
                inv[row][j] = sub(inv[row][j].clone(), mul(f.clone(), inv[c][j].clone()));
            }
        }
    }
    (0..r * r).map(|i| mul(var(i / r), inv[i / r][i % r].clone())).collect()
}

/// The test input [`choose_iters`] runs: each input source's own waveform over the circuit's simulation time (at
/// least 10 ms, at most 50 ms), less its DC value; a source that does not move gets a 1 V sine at 1 kHz.
pub fn test_input(c: &Circuit, m: &DkModel, sr: f64) -> Vec<Vec<f64>> {
    own_input(c, &m.inputs, &m.u_op, sr).0
}

/// The input sources `inputs` sampled at `sr` over the circuit's simulation time (10 to 50 ms), less their
/// operating-point values `u_op`; a source that holds still becomes a 1 kHz sine of 1 V (flagged true). The input of
/// [`choose_iters`] ([`test_input`]) and of the app's Faust tab (`faustDrive`).
pub fn own_input(c: &Circuit, inputs: &[String], u_op: &[f64], sr: f64) -> (Vec<Vec<f64>>, Vec<bool>) {
    let stop = c.file.sim.simulate.as_ref().and_then(|s| s.stop).unwrap_or(0.01).clamp(0.01, 0.05);
    let n = (stop * sr) as usize;
    inputs
        .iter()
        .enumerate()
        .map(|(j, id)| {
            let w = crate::devices::sources::Wave::from_part(c.part(id).unwrap());
            let op = u_op.get(j).copied().unwrap_or(0.0);
            let u: Vec<f64> = (0..n).map(|k| w.value(k as f64 / sr) - op).collect();
            if u.iter().all(|x| x.abs() < 1e-9) {
                ((0..n).map(|k| (2.0 * std::f64::consts::PI * 1000.0 * k as f64 / sr).cr_sin()).collect(), true)
            } else {
                (u, false)
            }
        })
        .unzip()
}

/// The levels of the circuit's own input on which [`choose_iters`] chooses the iterations after the bound start.
pub const BOUND_LEVELS: [f64; 6] = [1.0, 0.03, 0.1, 0.3, 3.0, 10.0];

/// The fewest Newton iterations per sample (at most [`MAX_ITERS`]) with which the program, run on [`test_input`] at
/// every sample rate it holds, stays within [`ITERS_TOL`] (relative RMS) of the fully converged model. After the bound
/// start the input is also taken at the other [`BOUND_LEVELS`]: that start is furthest from the answer near the
/// diodes' knee, which the circuit's own input may cross in a few samples. Returns the count and a sentence for the
/// header.
pub fn choose_iters(c: &Circuit, m: &DkModel) -> (usize, String) {
    if m.nv == 0 {
        return (1, "no nonlinear port: one pass".into());
    }
    let mut need = if matches!(m.solver, Solver::Newton | Solver::Bound(_)) { 1 } else { 0 };
    let mut worst = 0.0f64;
    let bound = matches!(m.solver, Solver::Bound(_));
    let levels: &[f64] = if bound { &BOUND_LEVELS } else { &[1.0] };
    for (set, s) in m.sets.iter().enumerate() {
        for &level in levels {
            // one input in memory at a time, as the export's budget counts (scaled where it is)
            let u: Vec<Vec<f64>> = test_input(c, m, s.sr).into_iter().map(|x| x.into_iter().map(|v| v * level).collect()).collect();
            let (yref, _) = m.run_converged(set, &u, 1e-12, 200);
            let rms = |y: &[Vec<f64>]| y.iter().flatten().map(|x| x * x).sum::<f64>().sqrt();
            let scale = rms(&yref).max(1e-12);
            let mut mm = m.clone();
            let mut found = false;
            for ni in need..=MAX_ITERS {
                mm.iters = ni;
                let y = mm.run_mats(&mm.sets[set], &u);
                let e = y.iter().flatten().zip(yref.iter().flatten()).map(|(a, b)| (a - b) * (a - b)).sum::<f64>().sqrt() / scale;
                if e <= ITERS_TOL || !e.is_finite() && ni == MAX_ITERS {
                    need = ni;
                    found = true;
                    break;
                }
                if ni == MAX_ITERS {
                    worst = worst.max(e);
                }
            }
            if !found {
                need = MAX_ITERS;
            }
        }
    }
    let on = if bound { "the circuit's own input, from 0.03 to 10 times its level" } else { "the circuit's own input" };
    if worst > 0.0 {
        (need, format!("{need} iterations (the most), {worst:.1e} from the converged model on {on}"))
    } else {
        (need, format!("the fewest that stay within {ITERS_TOL:.0e} of the converged model on {on}"))
    }
}

/// `e` with every V(i) renamed V(i + off), keeping the sharing of its subexpressions.
fn shift(e: &E, off: usize, memo: &mut HashMap<*const Ex, E>) -> E {
    if off == 0 {
        return e.clone();
    }
    let key = Rc::as_ptr(e);
    if let Some(x) = memo.get(&key) {
        return x.clone();
    }
    let mut s = |x: &E| shift(x, off, memo);
    let r = match &**e {
        Ex::C(_) => e.clone(),
        Ex::V(i) => var(i + off),
        Ex::Add(a, b) => Rc::new(Ex::Add(s(a), s(b))),
        Ex::Mul(a, b) => Rc::new(Ex::Mul(s(a), s(b))),
        Ex::Div(a, b) => Rc::new(Ex::Div(s(a), s(b))),
        Ex::Exp(a) => Rc::new(Ex::Exp(s(a))),
        Ex::Ln(a) => Rc::new(Ex::Ln(s(a))),
        Ex::Sqrt(a) => Rc::new(Ex::Sqrt(s(a))),
        Ex::QbSqrt(a) => Rc::new(Ex::QbSqrt(s(a))),
        Ex::Tan(a) => Rc::new(Ex::Tan(s(a))),
        Ex::Max(a, b) => Rc::new(Ex::Max(s(a), s(b))),
        Ex::Sel(c, a, b) => Rc::new(Ex::Sel(s(c), s(a), s(b))),
    };
    memo.insert(key, r.clone());
    r
}

impl DkModel {
    /// The program run in Rust on the matrices of `set`: `u[j][n]` the input deviations, returns `y[o][n]` the output
    /// deviations. Same iterations, same step limit, same elimination as the Faust program.
    /// With oversampling, `u` and the result are at the program's rate and the run goes through the same filters.
    pub fn run(&self, set: usize, u: &[Vec<f64>]) -> Vec<Vec<f64>> {
        self.run_os(&self.sets[set], u)
    }

    /// The program's sample rate of `set` (its matrices' rate divided by the oversampling).
    pub fn out_sr(&self, set: usize) -> f64 {
        self.sets[set].sr / self.os as f64
    }

    /// [`DkModel::run`] with the live controls at `theta` (one value per control, in [`DkModel::controls`] order).
    pub fn run_at(&self, set: usize, theta: &[f64], u: &[Vec<f64>]) -> Vec<Vec<f64>> {
        self.run_os(&self.mats_at(set, theta), u)
    }

    /// [`DkModel::run_mats`] between the oversampling filters, summed in the program's order: each sub-step's input is
    /// K times a polyphase branch of the filter on the input, and each output the sum of the branches on the sub-step
    /// outputs, latest first.
    fn run_os(&self, m: &DkMats, u: &[Vec<f64>]) -> Vec<Vec<f64>> {
        let k = self.os;
        if k <= 1 {
            return self.run_mats(m, u);
        }
        let h = os_filter(k);
        let len = u.first().map_or(0, |x| x.len());
        // branch r applied at sample n of x: h[r] x[n] + h[K + r] x[n - 1] + ...
        let branch = |x: &[f64], r: usize, n: usize| -> f64 { (0..).map(|l| l * k + r).take_while(|&i| i < h.len()).enumerate().filter(|&(l, _)| l <= n).fold(0.0, |acc, (l, i)| acc + h[i] * x[n - l]) };
        let uh: Vec<Vec<f64>> = u.iter().map(|x| (0..len * k).map(|s| k as f64 * branch(x, s % k, s / k)).collect()).collect();
        let yh = self.run_mats(m, &uh);
        yh.iter()
            .map(|y| {
                let sub: Vec<Vec<f64>> = (0..k).map(|r| (0..len).map(|n| y[n * k + r]).collect()).collect();
                (0..len).map(|n| (0..k).fold(0.0, |acc, r| acc + branch(&sub[k - 1 - r], r, n))).collect()
            })
            .collect()
    }

    /// The matrices of `set` with the live controls at `theta`, computed as the program computes them at control rate.
    pub fn mats_at(&self, set: usize, theta: &[f64]) -> DkMats {
        let m0 = &self.sets[set];
        let Some(wb) = &m0.wb else { return m0.clone() };
        let r = self.vres.len();
        let mut vals: Vec<f64> = self.vres.iter().map(|v| eval(&v.dr, theta)).collect();
        vals.extend(wb.w.iter().flatten());
        let s: Mat = (0..r).map(|a| (0..r).map(|b| eval(&self.s[a * r + b], &vals)).collect()).collect();
        // S L, then X + K (S L), summed in the program's order
        let sl = |l: &Mat| -> Mat { (0..r).map(|a| (0..l[0].len()).map(|j| (0..r).fold(0.0, |acc, b| acc + s[a][b] * l[b][j])).collect()).collect() };
        let sv = |l: &[f64]| -> Vec<f64> { (0..r).map(|a| (0..r).fold(0.0, |acc, b| acc + s[a][b] * l[b])).collect() };
        let upd = |x: &Mat, kk: &Mat, y: &Mat| -> Mat { x.iter().enumerate().map(|(i, row)| row.iter().enumerate().map(|(j, &x0)| (0..r).fold(x0, |acc, a| acc + kk[i][a] * y[a][j])).collect()).collect() };
        let updv = |x: &[f64], kk: &Mat, y: &[f64]| -> Vec<f64> { x.iter().enumerate().map(|(i, &x0)| (0..r).fold(x0, |acc, a| acc + kk[i][a] * y[a])).collect() };
        let (sx, su, sq) = (sl(&wb.lx), sl(&wb.lu), sl(&wb.lq));
        let (s0, si) = (sv(&wb.l0), sv(&self.i_op));
        DkMats {
            sr: m0.sr,
            a: upd(&m0.a, &wb.kx, &sx),
            b: upd(&m0.b, &wb.kx, &su),
            c: upd(&m0.c, &wb.kx, &sq),
            d: upd(&m0.d, &wb.kv, &sx),
            e: upd(&m0.e, &wb.kv, &su),
            f: upd(&m0.f, &wb.kv, &sq),
            g: upd(&m0.g, &wb.ky, &sx),
            h: upd(&m0.h, &wb.ky, &su),
            k: upd(&m0.k, &wb.ky, &sq),
            c0: updv(&m0.c0, &wb.kv, &s0),
            a0: updv(&m0.a0, &wb.kx, &si),
            g0: updv(&m0.g0, &wb.ky, &si),
            wb: m0.wb.clone(),
            table: m0.table.clone(),
        }
    }

    /// The response of a model without ports (nq = 0) from each input to each output, `[output][input]`, at the analog
    /// frequency `f` (Hz): the trapezoidal rule is the bilinear transform, so z = (1 + s T/2) / (1 - s T/2) with
    /// s = j 2π f, and the result is the circuit's AC response wherever the model is exact. None when there are ports.
    pub fn response(&self, m: &DkMats, f: f64) -> Option<Vec<Vec<crate::num::C64>>> {
        use crate::num::C64;
        if self.nq > 0 {
            return None;
        }
        let nx = self.nx;
        let wt = std::f64::consts::PI * f / m.sr;
        let z = C64::new(1.0, wt) / C64::new(1.0, -wt);
        let mut out = vec![vec![C64::new(0.0, 0.0); self.inputs.len()]; self.outputs.len()];
        for j in 0..self.inputs.len() {
            let a: Vec<Vec<C64>> = (0..nx).map(|i| (0..nx).map(|c| C64::new(if i == c { 1.0 } else { 0.0 }, 0.0) * z - C64::new(m.a[i][c], 0.0)).collect()).collect();
            let b: Vec<C64> = (0..nx).map(|i| C64::new(m.b[i][j], 0.0)).collect();
            let x = csolve(a, b);
            for (o, row) in out.iter_mut().enumerate() {
                let mut y = C64::new(m.h[o][j], 0.0);
                for i in 0..nx {
                    y += C64::new(m.g[o][i], 0.0) * x[i];
                }
                row[j] = y;
            }
        }
        Some(out)
    }

    fn run_mats(&self, m: &DkMats, u: &[Vec<f64>]) -> Vec<Vec<f64>> {
        let len = u.first().map_or(0, |x| x.len());
        let (nx, nv, nq) = (self.nx, self.nv, self.nq);
        let mut x = vec![0.0; nx];
        let mut v = self.v_op.clone();
        let mut y = vec![vec![0.0; len]; self.outputs.len()];
        let mut un = vec![0.0; u.len()];
        for n in 0..len {
            for (j, s) in u.iter().enumerate() {
                un[j] = s[n];
            }
            let dx = matvec(&m.d, &x);
            let eu = matvec(&m.e, &un);
            let p: Vec<f64> = (0..nv).map(|i| dx[i] + eu[i] + m.c0[i]).collect();
            let mut br = self.start(m, &p, &mut v);
            let mut ql = if self.iters == 0 { self.q.iter().map(|e| eval(e, &v)).collect() } else { Vec::new() };
            for _ in 0..self.iters {
                ql = self.newton(m, &p, &mut v, br.as_mut());
            }
            let qt: Vec<f64> = (0..nq).map(|a| ql.get(a).copied().unwrap_or(0.0) - self.q_op[a]).collect();
            for o in 0..y.len() {
                y[o][n] = dot(&m.g[o], &x) + dot(&m.h[o], &un) + dot(&m.k[o], &qt) + m.g0[o];
            }
            let xn: Vec<f64> = (0..nx).map(|i| dot(&m.a[i], &x) + dot(&m.b[i], &un) + dot(&m.c[i], &qt) + m.a0[i]).collect();
            x = xn;
        }
        y
    }

    /// Like [`DkModel::run`], but each sample iterates until the Newton step is below `tol` (V), at most `max` times:
    /// returns the outputs and the number of iterations each sample took.
    pub fn run_converged(&self, set: usize, u: &[Vec<f64>], tol: f64, max: usize) -> (Vec<Vec<f64>>, Vec<usize>) {
        self.converge(&self.sets[set], u, tol, max, &mut |_| {})
    }

    /// [`DkModel::run_converged`] on the matrices `m`, calling `each` with every sample's p = D x + E u + c0.
    fn converge(&self, m: &DkMats, u: &[Vec<f64>], tol: f64, max: usize, each: &mut dyn FnMut(&[f64])) -> (Vec<Vec<f64>>, Vec<usize>) {
        let len = u.first().map_or(0, |x| x.len());
        let (nx, nv, nq) = (self.nx, self.nv, self.nq);
        let mut x = vec![0.0; nx];
        let mut v = self.v_op.clone();
        let mut y = vec![vec![0.0; len]; self.outputs.len()];
        let mut its = vec![0; len];
        let mut un = vec![0.0; u.len()];
        for n in 0..len {
            for (j, s) in u.iter().enumerate() {
                un[j] = s[n];
            }
            let dx = matvec(&m.d, &x);
            let eu = matvec(&m.e, &un);
            let p: Vec<f64> = (0..nv).map(|i| dx[i] + eu[i] + m.c0[i]).collect();
            each(&p);
            let mut ql = Vec::new();
            for it in 1..=max {
                let before = v.clone();
                ql = self.newton(m, &p, &mut v, None);
                its[n] = it;
                if v.iter().zip(&before).all(|(a, b)| (a - b).abs() <= tol) {
                    break;
                }
            }
            let qt: Vec<f64> = (0..nq).map(|a| ql.get(a).copied().unwrap_or(0.0) - self.q_op[a]).collect();
            for o in 0..y.len() {
                y[o][n] = dot(&m.g[o], &x) + dot(&m.h[o], &un) + dot(&m.k[o], &qt);
            }
            x = (0..nx).map(|i| dot(&m.a[i], &x) + dot(&m.b[i], &un) + dot(&m.c[i], &qt)).collect();
        }
        (y, its)
    }

    /// The start of the Newton steps: the last sample's port voltages, or the table's, the omega function's or the
    /// bound's; with the bound, the bracket of the answer the steps keep to.
    fn start(&self, m: &DkMats, p: &[f64], v: &mut [f64]) -> Option<(f64, f64)> {
        match &self.solver {
            Solver::Newton => {}
            Solver::Table => v[0] = m.table.as_ref().expect("a port table in every set").at(p[0]),
            Solver::Omega(o) => v[0] = o.at(p[0], m.f[0][0]),
            Solver::Bound(b) => {
                let (v0, lo, hi) = b.at(p[0], m.f[0][0]);
                v[0] = v0;
                return Some((lo, hi));
            }
        }
        None
    }

    /// The port voltage at `p` from `v`, Newton to convergence (one port voltage).
    fn solve_at(&self, m: &DkMats, p: f64, v: f64) -> f64 {
        let mut vv = [v];
        for _ in 0..500 {
            let before = vv[0];
            self.newton(m, &[p], &mut vv, None);
            if (vv[0] - before).abs() <= 1e-14 * (1.0 + before.abs()) {
                break;
            }
        }
        vv[0]
    }

    /// Takes the `table` solver: a table of the port voltage against p in every set, over the range of p the
    /// circuit's own input reaches, widened by half of it on each side, with the fewest points (a power of two,
    /// 128 to [`TABLE_MAX`]) that interpolate within [`TABLE_TOL`]. Beyond the range the table is extrapolated and the
    /// Newton steps do the rest.
    pub fn use_table(&mut self, c: &Circuit) -> Result<(), Vec<Diag>> {
        let fix = "Use --solver newton.";
        if self.nv != 1 {
            return Err(bad(format!("The table solver needs one port voltage, and this circuit has {}.", self.nv), fix));
        }
        let live = self.live_entries();
        if (0..self.nq).any(|a| live.contains(&('F', 0, a))) {
            return Err(bad(
                "The table solver needs a port that the live controls leave alone, and a slider here changes the resistance the port sees.",
                "Freeze that control (--controls with the others, or none), or use --solver newton.",
            ));
        }
        let mut ranges = Vec::new();
        for m in &self.sets {
            let u = test_input(c, self, m.sr);
            let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
            self.converge(m, &u, 1e-12, 200, &mut |p| {
                lo = lo.min(p[0]);
                hi = hi.max(p[0]);
            });
            let span = (hi - lo).max(1e-3);
            ranges.push((lo - span / 2.0, hi + span / 2.0));
        }
        let mut n = 128;
        let tables = loop {
            let mut tables = Vec::new();
            for (m, &(lo, hi)) in self.sets.iter().zip(&ranges) {
                let dp = (hi - lo) / (n - 1) as f64;
                let mut v = self.solve_at(m, lo, self.v_op[0]);
                let mut vals = Vec::with_capacity(n);
                for i in 0..n {
                    v = self.solve_at(m, lo + i as f64 * dp, v);
                    vals.push(v);
                }
                let mut t = PortTable { p0: lo, idp: 1.0 / dp, v: vals, err: 0.0 };
                for i in 0..n - 1 {
                    let p = lo + (i as f64 + 0.5) * dp;
                    t.err = t.err.max((t.at(p) - self.solve_at(m, p, t.v[i])).abs());
                }
                tables.push(t);
            }
            if n >= TABLE_MAX || tables.iter().all(|t| t.err <= TABLE_TOL) {
                break tables;
            }
            n *= 2;
        };
        for (m, t) in self.sets.iter_mut().zip(tables) {
            m.table = Some(t);
        }
        self.solver = Solver::Table;
        Ok(())
    }

    /// Takes the `omega` solver: one diode port (a diode, or diodes between the same two nodes), whose diodes facing
    /// each way share N and the temperature. Their breakdown is left out, so a diode alone in its direction that
    /// breaks down below [`OMEGA_BV`] is refused.
    pub fn use_omega(&mut self) -> Result<(), Vec<Diag>> {
        let fix = "Use --solver newton or table.";
        if self.nv != 1 || self.nq != 1 || self.ports.len() != 1 || self.ports[0].kind != "diode" {
            let what: Vec<String> = self.ports.iter().map(|p| format!("{} ({})", p.id, p.kind)).collect();
            return Err(bad(format!("The omega solver needs a single diode port (a diode, or diodes between the same two nodes), and this circuit has {}.", what.join(", ")), fix));
        }
        let ds = self.ports[0].diodes.clone();
        let mut dirs = Vec::new();
        for o in [1.0, -1.0] {
            let g: Vec<&PortDiode> = ds.iter().filter(|d| d.o == o).collect();
            let Some(first) = g.first() else { continue };
            if let Some(d) = g.iter().find(|d| (d.vte - first.vte).abs() > 1e-12 * first.vte) {
                return Err(bad(format!("The omega solver needs the diodes that face the same way to share N and the temperature, and {} and {} differ.", first.id, d.id), fix));
            }
            dirs.push(((g.iter().map(|d| d.is).sum::<f64>(), first.vte), g));
        }
        let both = dirs.len() == 2;
        for d in &ds {
            match d.bv {
                Some(bv) if !both && bv < OMEGA_BV => {
                    return Err(bad(format!("The omega solver leaves out breakdown, and {} breaks down at {} V.", d.id, super::short(bv)), fix));
                }
                Some(bv) if !both => self.ignored.push(format!("{}: its breakdown at {} V (omega solver)", d.id, super::short(bv))),
                _ => {}
            }
        }
        if let Some(m) = self.sets.iter().find(|m| m.f[0][0] >= 0.0) {
            return Err(bad(format!("The omega solver needs the port to see a resistance, and at {} Hz it sees none.", m.sr), fix));
        }
        self.solver = Solver::Omega(OmegaPort { fwd: dirs[0].0, rev: dirs.get(1).map(|d| d.0), gmin: GMIN * ds.len() as f64 });
        Ok(())
    }

    /// Takes the bound start ([`BoundPort`]) for Newton where its bracket holds: one port voltage, a diode port (a
    /// diode, or diodes between the same two nodes, with their charges and breakdown), which every set sees through a
    /// resistance, its charges' F entries of the same sign, at the controls' values in the file and at every corner of
    /// the live controls that reach F. Elsewhere Newton starts from the last sample. Returns whether it took it.
    pub fn use_bound(&mut self) -> bool {
        if self.solver != Solver::Newton || self.nv != 1 || self.ports.len() != 1 || self.ports[0].kind != "diode" {
            return false;
        }
        let ok = |m: &DkMats| m.f[0][0] < 0.0 && m.f[0].iter().all(|&f| f <= 0.0);
        if !self.sets.iter().all(ok) {
            return false;
        }
        let live = self.live_entries();
        if (0..self.nq).any(|a| live.contains(&('F', 0, a))) {
            // the corners of the live controls, at most 2^8 of them (the first eight controls, the others at their value)
            let n = self.controls.len().min(8);
            for corner in 0..1usize << n {
                let theta: Vec<f64> = self.controls.iter().enumerate().map(|(i, k)| if i >= n { k.value } else if corner >> i & 1 == 1 { k.max } else { k.min }).collect();
                if !(0..self.sets.len()).all(|s| ok(&self.mats_at(s, &theta))) {
                    return false;
                }
            }
        }
        self.solver = Solver::Bound(BoundPort::of(&self.ports[0].diodes));
        true
    }

    /// How the port voltages are found, for the header.
    pub fn solver_text(&self) -> String {
        let it = |n: usize| format!("{n} Newton iteration{}", if n == 1 { "" } else { "s" });
        match &self.solver {
            Solver::Newton => format!("solved by {} per sample", it(self.iters)),
            Solver::Bound(_) => format!("solved by {} per sample from a bound on the port voltage", it(self.iters)),
            Solver::Table => {
                let n = self.sets[0].table.as_ref().map_or(0, |t| t.v.len());
                let err = self.sets.iter().filter_map(|m| m.table.as_ref()).fold(0.0f64, |a, t| a.max(t.err));
                let then = if self.iters == 0 { String::new() } else { format!(" then {}", it(self.iters)) };
                format!("read from a table of {n} points per rate (interpolation within {err:.0e} V){then}")
            }
            Solver::Omega(_) => {
                let then = if self.iters == 0 { String::new() } else { format!(" then {}", it(self.iters)) };
                format!("given by the Wright omega function{then}")
            }
        }
    }

    /// One Newton step on the port voltages `v`, limited, or with a bracket `br` (one port voltage) kept inside it: the
    /// residual's sign moves one end to `v`, and a step that would leave it takes its middle. Returns the currents of
    /// the model linearized at the old `v` and taken at the unlimited new one, q(v) - dq/dv d. They satisfy the linear
    /// network's equations exactly, so a sample whose iteration has not converged still feeds the states currents the
    /// circuit can carry.
    fn newton(&self, m: &DkMats, p: &[f64], v: &mut [f64], br: Option<&mut (f64, f64)>) -> Vec<f64> {
        let (nv, nq) = (self.nv, self.nq);
        let q: Vec<f64> = self.q.iter().map(|e| eval(e, v)).collect();
        let jq: Vec<Vec<f64>> = self.jq.iter().map(|r| r.iter().map(|e| eval(e, v)).collect()).collect();
        let mut g = vec![0.0; nv];
        let mut jm = zeros(nv, nv);
        for i in 0..nv {
            g[i] = v[i] - p[i] - dot(&m.f[i], &q);
            for j in 0..nv {
                jm[i][j] = if i == j { 1.0 } else { 0.0 } - (0..nq).map(|a| m.f[i][a] * jq[a][j]).sum::<f64>();
            }
        }
        let d = solve(jm, g.clone());
        match br {
            Some(b) => {
                if g[0] > 0.0 {
                    b.1 = v[0];
                } else {
                    b.0 = v[0];
                }
                let vn = v[0] - d[0];
                v[0] = if vn < b.0 || vn > b.1 { 0.5 * (b.0 + b.1) } else { vn };
            }
            None => {
                for i in 0..nv {
                    v[i] = self.lims[i].apply(v[i], v[i] - d[i]);
                }
            }
        }
        (0..nq).map(|a| q[a] - (0..nv).map(|j| jq[a][j] * d[j]).sum::<f64>()).collect()
    }

    /// The Faust program.
    pub fn faust(&self, head: &str) -> String {
        let (nx, nv, nq) = (self.nx, self.nv, self.nq);
        let (nu, ny) = (self.inputs.len(), self.outputs.len());
        let multi = self.sets.len() > 1;
        let mut t = String::from(head);
        wln!(t, "import(\"stdfaust.lib\");");
        wln!(t);
        if multi {
            let srs: Vec<f64> = self.sets.iter().map(|s| s.sr / self.os as f64).collect();
            let cuts: Vec<String> = srs.windows(2).map(|w| format!("(ma.SR > {})", super::fnum((w[0] + w[1]) / 2.0))).collect();
            wln!(t, "// one set of matrices per sample rate ({}): the nearest is taken at init", srs.iter().map(|s| format!("{s}")).collect::<Vec<_>>().join(", "));
            wln!(t, "sri = {};", cuts.join(" + "));
            let args: Vec<String> = (0..srs.len()).map(|i| format!("c{i}")).collect();
            wln!(t, "rate({}) = ba.selectn({}, sri, {});", args.join(", "), srs.len(), args.join(", "));
            wln!(t);
        }
        // a coefficient across the sets as (negative, text of its magnitude, is 1), or None when it is 0 in every set
        let coef = |get: &dyn Fn(&DkMats) -> f64, thr: f64| -> Option<(bool, String, bool)> {
            let vals: Vec<f64> = self.sets.iter().map(get).collect();
            if vals.iter().all(|v| v.abs() <= thr) {
                return None;
            }
            if multi && vals.windows(2).any(|w| w[0] != w[1]) {
                Some((false, format!("rate({})", vals.iter().map(|v| super::fnum(*v)).collect::<Vec<_>>().join(", ")), false))
            } else {
                Some((vals[0] < 0.0, super::fnum(vals[0].abs()), vals[0].abs() == 1.0))
            }
        };
        // a sum of terms (negative, coefficient, is 1, factor), as Faust text
        let sum = |terms: Vec<(bool, String, bool, String)>| -> String {
            let mut out = String::new();
            for (i, (neg, cf, one, f)) in terms.iter().enumerate() {
                let body = if f.is_empty() { cf.clone() } else if *one { f.clone() } else { format!("{cf}*{f}") };
                match (i, neg) {
                    (0, false) => out += &body,
                    (0, true) => out += &format!("0.0 - {body}"),
                    (_, false) => out += &format!(" + {body}"),
                    (_, true) => out += &format!(" - {body}"),
                }
            }
            if out.is_empty() {
                "0.0".into()
            } else {
                out
            }
        };
        let live = self.live_entries();
        // one row: blocks of (matrix getter, variable names, matrix letter); a live entry or constant is a name defined
        // at control rate
        type Get<'a> = Box<dyn Fn(&DkMats, usize, usize) -> f64 + 'a>;
        let row = |blocks: &[(&Get, &[String], char)], i: usize, constant: Option<&dyn Fn(&DkMats) -> f64>, lc: Option<String>| -> String {
            let mut rowmax = 0.0f64;
            for s in &self.sets {
                for (g, names, _) in blocks {
                    for j in 0..names.len() {
                        rowmax = rowmax.max(g(s, i, j).abs());
                    }
                }
            }
            let thr = rowmax * 1e-14;
            let mut terms = Vec::new();
            for (g, names, letter) in blocks {
                for (j, nm) in names.iter().enumerate() {
                    if live.contains(&(*letter, i, j)) {
                        terms.push((false, format!("{letter}{i}_{j}"), false, nm.clone()));
                    } else if let Some((neg, cf, one)) = coef(&|s: &DkMats| g(s, i, j), thr) {
                        terms.push((neg, cf, one, nm.clone()));
                    }
                }
            }
            if let Some(n) = lc {
                terms.push((false, n, false, String::new()));
            } else if let Some((neg, cf, one)) = constant.and_then(|f| coef(f, 0.0)) {
                terms.push((neg, cf, one, String::new()));
            }
            sum(terms)
        };
        let xs: Vec<String> = (0..nx).map(|i| format!("x{i}")).collect();
        let ws: Vec<String> = (0..nv).map(|i| format!("w{i}")).collect();
        let us: Vec<String> = (0..nu).map(|i| format!("u{i}")).collect();
        let vs: Vec<String> = (0..nv).map(|i| format!("v{i}")).collect();
        let qs: Vec<String> = (0..nq).map(|i| format!("q{i}")).collect();
        let ga: Get = Box::new(|s: &DkMats, i, j| s.a[i][j]);
        let gb: Get = Box::new(|s: &DkMats, i, j| s.b[i][j]);
        let gc: Get = Box::new(|s: &DkMats, i, j| s.c[i][j]);
        let gd: Get = Box::new(|s: &DkMats, i, j| s.d[i][j]);
        let ge: Get = Box::new(|s: &DkMats, i, j| s.e[i][j]);
        let gg: Get = Box::new(|s: &DkMats, i, j| s.g[i][j]);
        let gh: Get = Box::new(|s: &DkMats, i, j| s.h[i][j]);
        let gk: Get = Box::new(|s: &DkMats, i, j| s.k[i][j]);

        let nr = self.vres.len();
        if nr > 0 {
            let wb = |s: &DkMats| s.wb.clone().expect("Woodbury factors in every set");
            wln!(t, "// live controls (sliders), each starting at its value in the circuit file");
            for (ci, ct) in self.controls.iter().enumerate() {
                let (step, meta) = if ct.key == "pos" { (0.001, String::new()) } else { ((ct.max - ct.min) / 1000.0, format!(" [unit:ohm]{}", if ct.log && ct.min > 0.0 { " [scale:log]" } else { "" })) };
                wln!(t, "ctl{ci} = hslider(\"{}{meta}\", {}, {}, {}, {});", super::quoted(&ct.part), super::fnum(ct.value), super::fnum(ct.min), super::fnum(ct.max), super::fnum(step));
            }
            wln!(t);
            wln!(t, "// the resistances they set, less their value in the file (ohms)");
            let ctls: Vec<String> = (0..self.controls.len()).map(|i| format!("ctl{i}")).collect();
            for (a, v) in self.vres.iter().enumerate() {
                let (defs, outs) = faust_scope(std::slice::from_ref(&v.dr), &ctls);
                write_fn(&mut t, &format!("dr{a}"), &defs, &outs);
            }
            wln!(t);
            wln!(t, "// Woodbury update at control rate: S = dR (I - W dR)^-1, then each live matrix entry X + K S L");
            for a in 0..nr {
                for b in 0..nr {
                    let txt = coef(&|s: &DkMats| wb(s).w[a][b], 0.0).map_or("0.0".to_string(), |(neg, cf, _)| if neg { format!("(0.0 - {cf})") } else { cf });
                    wln!(t, "wb{a}_{b} = {txt};");
                }
            }
            let mut names: Vec<String> = (0..nr).map(|a| format!("dr{a}")).collect();
            names.extend((0..nr * nr).map(|i| format!("wb{}_{}", i / nr, i % nr)));
            let (defs, outs) = faust_scope(&self.s, &names);
            write_fn(&mut t, "smat", &defs, &outs);
            for i in 0..nr * nr {
                wln!(t, "s{}_{} = smat : ba.selector({i}, {});", i / nr, i % nr, nr * nr);
            }
            // S L: one name per row of S and column of L that a live entry uses
            type LGet = Box<dyn Fn(&Wb, usize, usize) -> f64>;
            let groups: [(&str, usize, LGet, &str); 3] = [
                ("lx", nx, Box::new(|w: &Wb, b: usize, j: usize| w.lx[b][j]), "ADG"),
                ("lu", nu, Box::new(|w: &Wb, b: usize, j: usize| w.lu[b][j]), "BEH"),
                ("lq", nq, Box::new(|w: &Wb, b: usize, j: usize| w.lq[b][j]), "CFK"),
            ];
            for (name, n, get, letters) in &groups {
                for j in 0..*n {
                    if !live.iter().any(|&(l, _, jj)| jj == j && letters.contains(l)) {
                        continue;
                    }
                    for a in 0..nr {
                        let terms: Vec<(bool, String, bool, String)> = (0..nr).filter_map(|b| coef(&|s: &DkMats| get(&wb(s), b, j), 0.0).map(|(neg, cf, one)| (neg, cf, one, format!("s{a}_{b}")))).collect();
                        wln!(t, "{name}{a}_{j} = {};", sum(terms));
                    }
                }
            }
            // S l0 (port voltages) and S i_op (states and outputs)
            for (name, letters) in [("lo", "p"), ("li", "xy")] {
                if !live.iter().any(|&(l, _, _)| letters.contains(l)) {
                    continue;
                }
                for a in 0..nr {
                    let terms: Vec<(bool, String, bool, String)> = (0..nr)
                        .filter_map(|b| {
                            let c = if name == "lo" { coef(&|s: &DkMats| wb(s).l0[b], 0.0) } else { coef(&|_: &DkMats| self.i_op[b], 0.0) };
                            c.map(|(neg, cf, one)| (neg, cf, one, format!("s{a}_{b}")))
                        })
                        .collect();
                    wln!(t, "{name}{a} = {};", sum(terms));
                }
            }
            // the live entries
            let mut entries: Vec<&(char, usize, usize)> = live.iter().collect();
            entries.sort();
            for &&(letter, i, j) in &entries {
                type Pick = (Box<dyn Fn(&DkMats) -> f64>, Box<dyn Fn(&Wb, usize) -> f64>, String);
                let (x0, kk, lname): Pick = match letter {
                    'A' => (Box::new(move |s: &DkMats| s.a[i][j]), Box::new(move |w: &Wb, a: usize| w.kx[i][a]), "lx".into()),
                    'B' => (Box::new(move |s: &DkMats| s.b[i][j]), Box::new(move |w: &Wb, a: usize| w.kx[i][a]), "lu".into()),
                    'C' => (Box::new(move |s: &DkMats| s.c[i][j]), Box::new(move |w: &Wb, a: usize| w.kx[i][a]), "lq".into()),
                    'D' => (Box::new(move |s: &DkMats| s.d[i][j]), Box::new(move |w: &Wb, a: usize| w.kv[i][a]), "lx".into()),
                    'E' => (Box::new(move |s: &DkMats| s.e[i][j]), Box::new(move |w: &Wb, a: usize| w.kv[i][a]), "lu".into()),
                    'F' => (Box::new(move |s: &DkMats| s.f[i][j]), Box::new(move |w: &Wb, a: usize| w.kv[i][a]), "lq".into()),
                    'G' => (Box::new(move |s: &DkMats| s.g[i][j]), Box::new(move |w: &Wb, a: usize| w.ky[i][a]), "lx".into()),
                    'H' => (Box::new(move |s: &DkMats| s.h[i][j]), Box::new(move |w: &Wb, a: usize| w.ky[i][a]), "lu".into()),
                    'K' => (Box::new(move |s: &DkMats| s.k[i][j]), Box::new(move |w: &Wb, a: usize| w.ky[i][a]), "lq".into()),
                    // constants: x' (Kx S i_op), p (c0 + Kv S l0), y (Ky S i_op)
                    'x' => (Box::new(|_: &DkMats| 0.0), Box::new(move |w: &Wb, a: usize| w.kx[i][a]), "li".into()),
                    'p' => (Box::new(move |s: &DkMats| s.c0[i]), Box::new(move |w: &Wb, a: usize| w.kv[i][a]), "lo".into()),
                    _ => (Box::new(|_: &DkMats| 0.0), Box::new(move |w: &Wb, a: usize| w.ky[i][a]), "li".into()),
                };
                let mut terms = Vec::new();
                if let Some((neg, cf, one)) = coef(&|s: &DkMats| x0(s), 0.0) {
                    terms.push((neg, cf, one, String::new()));
                }
                let constant = letter.is_lowercase();
                for a in 0..nr {
                    if let Some((neg, cf, one)) = coef(&|s: &DkMats| kk(&wb(s), a), 0.0) {
                        terms.push((neg, cf, one, if constant { format!("{lname}{a}") } else { format!("{lname}{a}_{j}") }));
                    }
                }
                let name = if constant { format!("{letter}c{i}") } else { format!("{letter}{i}_{j}") };
                wln!(t, "{name} = {};", sum(terms));
            }
            wln!(t);
        }
        let lc = |letter: char, i: usize| live.contains(&(letter, i, usize::MAX)).then(|| format!("{letter}c{i}"));

        // the bound start keeps its steps in a bracket instead of limiting them
        let bound = matches!(self.solver, Solver::Bound(_));
        let lims: Vec<Lim> = if bound { vec![Lim::None; nv] } else { self.lims.clone() };
        if nv > 0 {
            wln!(t, "// port currents q(v) and their Jacobian dq/dv");
            let (defs, outs) = faust_scope(&self.q, &vs);
            write_fn(&mut t, &format!("fq({})", vs.join(", ")), &defs, &outs);
            let flat: Vec<E> = self.jq.iter().flatten().cloned().collect();
            let (defs, outs) = faust_scope(&flat, &vs);
            write_fn(&mut t, &format!("fj({})", vs.join(", ")), &defs, &outs);
            wln!(t);
            wln!(t, "NI = {}; // Newton iterations per sample{}", self.iters, if self.solver == Solver::Newton { "" } else { ", after the start" });
            wln!(t);
            if bound {
                let e = super::fnum(XL.cr_exp());
                wln!(t, "// the inverse of the exponential continued as its tangent above {XL}: the x of exl(x) = y, for y >= 1");
                wln!(t, "xli(y) = select2(y > {e}, log(y), {} + y/{e});", super::fnum(XL - 1.0));
            }
            if let Solver::Omega(_) = self.solver {
                write_omega(&mut t);
            }
            if self.solver == Solver::Table {
                let n = self.sets[0].table.as_ref().expect("a port table").v.len();
                wln!(t, "// the port voltage against p, {n} points per sample rate, the rates one after the other");
                wln!(t, "TN = {n};");
                let vals: Vec<String> = self.sets.iter().flat_map(|m| m.table.as_ref().expect("a port table").v.iter().map(|v| super::fnum(*v))).collect();
                wln!(t, "tw = waveform{{");
                for (i, ch) in vals.chunks(8).enumerate() {
                    wln!(t, "    {}{}", ch.join(", "), if (i + 1) * 8 < vals.len() { "," } else { "" });
                }
                wln!(t, "}};");
                wln!(t, "tv(i) = tw, int(i) : rdtable;");
                wln!(t);
            }
            if lims.iter().any(|l| *l != Lim::None) {
                wln!(t, "// junction voltage limiting of a Newton step from vo to vn (ngspice DEVpnjlim)");
                wln!(t, "pnj(vt, vc, vo, vn) = select2(fwd, select2(vn < 0.0, vn, select2(vn < ar, vn, ar)), lim)");
                wln!(t, "with {{");
                wln!(t, "    fwd = (vn > vc) & (abs(vn - vo) > 2.0*vt);");
                wln!(t, "    arg = 1.0 + (vn - vo)/vt;");
                wln!(t, "    lim = select2(vo > 0.0, vt*log(vn/vt), select2(arg > 0.0, vc, vo + vt*log(arg)));");
                wln!(t, "    ar = select2(vo > 0.0, 2.0*vo - 1.0, 0.0 - vo - 1.0);");
                wln!(t, "}};");
            }
            if lims.iter().any(|l| matches!(l, Lim::Sym { .. })) {
                wln!(t, "// forward limiting on either side of 0 (diodes both ways between the same nodes)");
                wln!(t, "pnf(vt, vc, vo, vn) = select2((vn > vc) & (abs(vn - vo) > 2.0*vt), vn, select2(vo > 0.0, vt*log(vn/vt), select2(arg > 0.0, vc, vo + vt*log(arg))))");
                wln!(t, "with {{");
                wln!(t, "    arg = 1.0 + (vn - vo)/vt;");
                wln!(t, "}};");
                wln!(t, "pnjs(vt, vc, vo, vn) = select2(vn >= 0.0, 0.0 - pnf(vt, vc, 0.0 - vo, 0.0 - vn), pnf(vt, vc, vo, vn));");
            }
            if lims.iter().any(|l| matches!(l, Lim::PnBv { .. })) {
                wln!(t, "// the same, in breakdown (reverse voltage beyond bv)");
                wln!(t, "pnjbv(vt, vc, bv, vtb, vo, vn) = select2(vn < min(0.0, 10.0*vtb - bv), pnj(vt, vc, vo, vn), 0.0 - (pnj(vtb, vc, 0.0 - (vo + bv), 0.0 - (vn + bv)) + bv));");
            }
            wln!(t);
        }
        let mut args = xs.clone();
        args.extend(ws.iter().cloned());
        args.extend(us.iter().cloned());
        let mut outs = Vec::new();
        outs.extend((0..nx).map(|i| format!("xn{i}")));
        outs.extend((0..nv).map(|i| format!("wn{i}")));
        outs.extend((0..ny).map(|i| format!("y{i}")));
        wln!(t, "// one sample: states x, port voltages w (less their operating point) and inputs u in;");
        wln!(t, "// the next states, port voltages and the outputs out");
        // dkstep, not dk: stdfaust.lib names dkmodels.lib `dk`, and a program that imports it
        // cannot define dk again
        wln!(t, "dkstep({}) = {}", args.join(", "), outs.join(", "));
        wln!(t, "with {{");
        if nv > 0 {
            for i in 0..nv {
                let c0 = |s: &DkMats| s.c0[i];
                wln!(t, "    p{i} = {};", row(&[(&gd, &xs, 'D'), (&ge, &us, 'E')], i, Some(&c0), lc('p', i)));
            }
            // Newton on the absolute port voltages
            let upd: Vec<String> = (0..nv)
                .map(|i| match lims[i] {
                    Lim::None => format!("v{i} - d{i}"),
                    Lim::Pn { vt, vcrit } => format!("pnj({}, {}, v{i}, v{i} - d{i})", lit(vt), lit(vcrit)),
                    Lim::PnBv { vt, vcrit, bv, vtb } => format!("pnjbv({}, {}, {}, {}, v{i}, v{i} - d{i})", lit(vt), lit(vcrit), lit(bv), lit(vtb)),
                    Lim::Sym { vt, vcrit } => format!("pnjs({}, {}, v{i}, v{i} - d{i})", lit(vt), lit(vcrit)),
                })
                .collect();
            // nwt takes and gives the port voltages and the linearized currents (it ignores the currents it takes)
            let lin: Vec<String> = (0..nq)
                .map(|a| {
                    let terms: Vec<String> = (0..nv).map(|j| format!(" - j{a}_{j}*d{j}")).collect();
                    format!("f{a}{}", terms.join(""))
                })
                .collect();
            let qin: Vec<String> = (0..nq).map(|a| format!("_q{a}")).collect();
            let mut nargs = vs.clone();
            let mut nouts = if bound { vec!["vb0".to_string()] } else { upd.clone() };
            if bound {
                // the bracket [lo, hi] of the answer, after the voltage
                nargs.extend(["lo".to_string(), "hi".to_string()]);
                nouts.extend(["lo1".to_string(), "hi1".to_string()]);
            }
            nargs.extend(qin);
            nouts.extend(lin);
            wln!(t, "    nwt({}) = {}", nargs.join(", "), nouts.join(", "));
            wln!(t, "    with {{");
            wln!(t, "        qv = fq({});", vs.join(", "));
            wln!(t, "        jv = fj({});", vs.join(", "));
            for a in 0..nq {
                wln!(t, "        f{a} = qv : ba.selector({a}, {nq});");
            }
            for a in 0..nq {
                for j in 0..nv {
                    wln!(t, "        j{a}_{j} = jv : ba.selector({}, {});", a * nv + j, nq * nv);
                }
            }
            for i in 0..nv {
                // g = v - p - F q(v), J = 1 - F dq/dv
                let fterms = |f: &dyn Fn(usize) -> String| -> Vec<(bool, String, bool, String)> {
                    (0..nq)
                        .filter_map(|a| if live.contains(&('F', i, a)) { Some((true, format!("F{i}_{a}"), false, f(a))) } else { coef(&|s: &DkMats| s.f[i][a], 0.0).map(|(neg, c, one)| (!neg, c, one, f(a))) })
                        .collect()
                };
                let mut g = vec![(false, String::new(), true, format!("v{i}")), (true, String::new(), true, format!("p{i}"))];
                g.extend(fterms(&|a| format!("f{a}")));
                wln!(t, "        b0_{i} = {};", sum(g));
                for j in 0..nv {
                    let mut a = if i == j { vec![(false, "1.0".to_string(), false, String::new())] } else { Vec::new() };
                    a.extend(fterms(&|a| format!("j{a}_{j}")));
                    wln!(t, "        a0_{i}_{j} = {};", sum(a));
                }
            }
            // elimination without pivoting, then back substitution
            for c in 0..nv {
                for r in c + 1..nv {
                    wln!(t, "        m{c}_{r} = a{c}_{r}_{c} / a{c}_{c}_{c};");
                    for j in c + 1..nv {
                        wln!(t, "        a{}_{r}_{j} = a{c}_{r}_{j} - m{c}_{r}*a{c}_{c}_{j};", c + 1);
                    }
                    wln!(t, "        b{}_{r} = b{c}_{r} - m{c}_{r}*b{c}_{c};", c + 1);
                }
            }
            for r in (0..nv).rev() {
                let mut s = format!("b{r}_{r}");
                for c in r + 1..nv {
                    s = format!("{s} - a{r}_{r}_{c}*d{c}");
                }
                wln!(t, "        d{r} = ({s}) / a{r}_{r}_{r};");
            }
            if bound {
                // the residual's sign moves one end of the bracket to v0; a step that would leave it takes its middle
                wln!(t, "        lo1 = select2(b0_0 > 0.0, v0, lo);");
                wln!(t, "        hi1 = select2(b0_0 > 0.0, hi, v0);");
                wln!(t, "        vn0 = v0 - d0;");
                wln!(t, "        vb0 = select2((vn0 < lo1) | (vn0 > hi1), vn0, 0.5*(lo1 + hi1));");
            }
            wln!(t, "    }};");
            // a constant across the sets, as text
            let ctext = |get: &dyn Fn(&DkMats) -> f64| coef(get, 0.0).map_or("0.0".to_string(), |(neg, cf, _)| if neg { format!("(0.0 - {cf})") } else { cf });
            let mut start: Vec<String> = (0..nv).map(|i| plus(&format!("w{i}"), self.v_op[i])).collect();
            match &self.solver {
                Solver::Newton => {}
                Solver::Table => {
                    wln!(t, "    // the start, read from the table (linear interpolation, extrapolated at the ends)");
                    wln!(t, "    ts = (p0 - {})*{};", ctext(&|m: &DkMats| m.table.as_ref().map_or(0.0, |x| x.p0)), ctext(&|m: &DkMats| m.table.as_ref().map_or(0.0, |x| x.idp)));
                    wln!(t, "    ti = max(0.0, min(TN - 2, floor(ts)));");
                    wln!(t, "    to = {};", if multi { "sri*TN" } else { "0" });
                    wln!(t, "    ta = tv(to + ti);");
                    wln!(t, "    tb = tv(to + ti + 1);");
                    wln!(t, "    vst = ta + (ts - ti)*(tb - ta);");
                    start[0] = "vst".into();
                }
                Solver::Omega(o) => {
                    let f = if live.contains(&('F', 0, 0)) { "F0_0".to_string() } else { ctext(&|m: &DkMats| m.f[0][0]) };
                    wln!(t, "    // the start, from the Wright omega function: the diodes that conduct for the sign of p");
                    wln!(t, "    rom = 0.0 - {f};");
                    wln!(t, "    gom = 1.0 + rom*{};", super::fnum(o.gmin));
                    wln!(t, "    oms(p, isat, vte, oth) = pp/gom - vte*omega(log(rom*isat/(gom*vte)) + pp/(gom*vte))");
                    wln!(t, "    with {{");
                    wln!(t, "        pp = p + rom*(isat - oth);");
                    wln!(t, "    }};");
                    let (is1, a1) = (super::fnum(o.fwd.0), super::fnum(o.fwd.1));
                    match o.rev {
                        None => {
                            wln!(t, "    vst = oms(p0, {is1}, {a1}, 0.0);");
                        }
                        Some((is2, a2)) => {
                            let (is2, a2) = (super::fnum(is2), super::fnum(a2));
                            wln!(t, "    vst = select2(p0 >= 0.0, 0.0 - oms(0.0 - p0, {is2}, {a2}, {is1}), oms(p0, {is1}, {a1}, {is2}));");
                        }
                    }
                    start[0] = "vst".into();
                }
                Solver::Bound(b) => {
                    let f = if live.contains(&('F', 0, 0)) { "F0_0".to_string() } else { ctext(&|m: &DkMats| m.f[0][0]) };
                    wln!(t, "    // the start: the port voltage bounded by |p| and by the current the resistance it sees lets through the");
                    wln!(t, "    // paths that conduct for the sign of p, and the bracket [0, start] of the answer");
                    wln!(t, "    rbd = 0.0 - {f};");
                    wln!(t, "    ap0 = abs(p0);");
                    let side = |s: f64| -> String {
                        b.paths.iter().filter(|x| x.dir == s).fold("ap0".to_string(), |acc, x| {
                            let shift = if x.shift == 0.0 { String::new() } else { format!("{} + ", super::fnum(x.shift)) };
                            format!("min({acc}, {shift}{}*xli({} + ap0*{}/rbd))", super::fnum(x.vt), super::fnum(1.0 + b.irev / x.is), super::fnum(1.0 / x.is))
                        })
                    };
                    wln!(t, "    bp0 = {};", side(1.0));
                    wln!(t, "    bn0 = {};", side(-1.0));
                    wln!(t, "    vst = select2(p0 >= 0.0, 0.0 - bn0, bp0);");
                    wln!(t, "    lo0 = select2(p0 >= 0.0, vst, 0.0);");
                    wln!(t, "    hi0 = select2(p0 >= 0.0, 0.0, vst);");
                    start[0] = "vst".into();
                }
            }
            if self.iters == 0 {
                // the start as it is: the currents of the port law at it
                for i in 0..nv {
                    wln!(t, "    v{i} = {};", start[i]);
                }
                wln!(t, "    qs = fq({});", vs.join(", "));
                for a in 0..nq {
                    wln!(t, "    q{a} = {};", plus(&format!("(qs : ba.selector({a}, {nq}))"), -self.q_op[a]));
                }
            } else {
                let nb = if bound { 2 } else { 0 };
                if bound {
                    start.extend(["lo0".to_string(), "hi0".to_string()]);
                }
                start.extend((0..nq).map(|_| "0.0".to_string()));
                wln!(t, "    vs = ({}) : seq(i, NI, nwt);", start.join(", "));
                for i in 0..nv {
                    wln!(t, "    v{i} = vs : ba.selector({i}, {});", nv + nb + nq);
                }
                // the states take the currents of the last linearization: exact once converged, bounded when not
                for a in 0..nq {
                    wln!(t, "    q{a} = {};", plus(&format!("(vs : ba.selector({}, {}))", nv + nb + a, nv + nb + nq), -self.q_op[a]));
                }
            }
            for i in 0..nv {
                wln!(t, "    wn{i} = {};", plus(&format!("v{i}"), -self.v_op[i]));
            }
        }
        for i in 0..nx {
            wln!(t, "    xn{i} = {};", row(&[(&ga, &xs, 'A'), (&gb, &us, 'B'), (&gc, &qs, 'C')], i, None, lc('x', i)));
        }
        for o in 0..ny {
            wln!(t, "    y{o} = {};", row(&[(&gg, &xs, 'G'), (&gh, &us, 'H'), (&gk, &qs, 'K')], o, None, lc('y', o)));
        }
        wln!(t, "}};");
        wln!(t);
        let nfb = nx + nv;
        let top = if self.os > 1 {
            self.write_os(&mut t, nfb, nu, ny);
            "dkos"
        } else {
            "dkstep"
        };
        if nfb == 0 {
            wln!(t, "process = {top};");
        } else {
            wln!(t, "process = {top} ~ si.bus({nfb}) : si.block({nfb}), si.bus({ny});");
        }
        t
    }

    /// The oversampled sample function `dkos`: K sub-steps of `dk`, the inputs through the polyphase interpolator and
    /// the outputs through the polyphase decimator of [`os_filter`] (the same branches `ph0` .. `phK-1`).
    fn write_os(&self, t: &mut String, nfb: usize, nu: usize, ny: usize) {
        let k = self.os;
        let h = os_filter(k);
        wln!(t, "// oversampling by {k}: branch r of the low-pass filter at {k} times the rate (taps r, {k} + r, ...),");
        wln!(t, "// {} taps in all, latency {OS_TAPS} samples", h.len());
        for r in 0..k {
            let terms: Vec<(bool, String, bool, String)> = (0..)
                .map(|l| l * k + r)
                .take_while(|&i| i < h.len())
                .enumerate()
                .filter(|&(_, i)| h[i] != 0.0)
                .map(|(l, i)| (h[i] < 0.0, super::fnum(h[i].abs()), false, if l == 0 { "x".to_string() } else { format!("x@{l}") }))
                .collect();
            wln!(t, "ph{r}(x) = {};", os_sum(terms));
        }
        wln!(t);
        let mut args: Vec<String> = (0..nfb).map(|i| format!("s{i}")).collect();
        args.extend((0..nu).map(|j| format!("u{j}")));
        let mut outs = Vec::new();
        if nfb > 0 {
            outs.push(format!("(o{} : si.bus({nfb}), si.block({ny}))", k - 1));
        }
        outs.extend((0..ny).map(|o| format!("yd{o}")));
        wln!(t, "// {k} sub-steps of dkstep per sample: inputs interpolated, outputs filtered and decimated");
        wln!(t, "dkos({}) = {}", args.join(", "), outs.join(", "));
        wln!(t, "with {{");
        for s in 0..k {
            for j in 0..nu {
                wln!(t, "    ui{s}_{j} = {}*ph{s}(u{j});", super::fnum(k as f64));
            }
            let state = if s == 0 { (0..nfb).map(|i| format!("s{i}")).collect::<Vec<_>>().join(", ") } else if nfb > 0 { format!("(o{} : si.bus({nfb}), si.block({ny}))", s - 1) } else { String::new() };
            let mut ins: Vec<String> = if state.is_empty() { Vec::new() } else { vec![state] };
            ins.extend((0..nu).map(|j| format!("ui{s}_{j}")));
            wln!(t, "    o{s} = {} : dkstep;", ins.join(", "));
            for o in 0..ny {
                wln!(t, "    y{s}_{o} = o{s} : ba.selector({}, {});", nfb + o, nfb + ny);
            }
        }
        for o in 0..ny {
            let terms: Vec<String> = (0..k).map(|r| format!("ph{r}(y{}_{o})", k - 1 - r)).collect();
            wln!(t, "    yd{o} = {};", terms.join(" + "));
        }
        wln!(t, "}};");
        wln!(t);
    }
}

impl DkModel {
    /// The matrix entries and constants the live controls change, as (letter, row, column): the column is `usize::MAX`
    /// for the constants `x` (of x'), `p` (of the port voltages) and `y` (of the outputs). An entry is live when its row
    /// of K and its column of L both have an entry above 1e-14 of the largest.
    fn live_entries(&self) -> std::collections::HashSet<(char, usize, usize)> {
        let mut out = std::collections::HashSet::new();
        let wbs: Vec<&Wb> = self.sets.iter().filter_map(|s| s.wb.as_ref()).collect();
        if wbs.is_empty() {
            return out;
        }
        let nr = self.vres.len();
        let big = |get: &dyn Fn(&Wb) -> &Mat| wbs.iter().flat_map(|w| get(w).iter().flatten()).fold(0.0f64, |m, x| m.max(x.abs())) * 1e-14;
        let rows = |get: &dyn Fn(&Wb) -> &Mat| -> Vec<bool> {
            let thr = big(get);
            (0..get(wbs[0]).len()).map(|i| wbs.iter().any(|w| get(w)[i].iter().any(|x| x.abs() > thr))).collect()
        };
        let cols = |get: &dyn Fn(&Wb) -> &Mat, n: usize| -> Vec<bool> {
            let thr = big(get);
            (0..n).map(|j| wbs.iter().any(|w| (0..nr).any(|b| get(w)[b][j].abs() > thr))).collect()
        };
        let (kx, kv, ky) = (rows(&|w| &w.kx), rows(&|w| &w.kv), rows(&|w| &w.ky));
        let (lx, lu, lq) = (cols(&|w| &w.lx, self.nx), cols(&|w| &w.lu, self.inputs.len()), cols(&|w| &w.lq, self.nq));
        for (letter, kr, lc) in [('A', &kx, &lx), ('B', &kx, &lu), ('C', &kx, &lq), ('D', &kv, &lx), ('E', &kv, &lu), ('F', &kv, &lq), ('G', &ky, &lx), ('H', &ky, &lu), ('K', &ky, &lq)] {
            for i in (0..kr.len()).filter(|&i| kr[i]) {
                for j in (0..lc.len()).filter(|&j| lc[j]) {
                    out.insert((letter, i, j));
                }
            }
        }
        let io = self.i_op.iter().any(|x| *x != 0.0);
        let l0 = wbs.iter().any(|w| w.l0.iter().any(|x| *x != 0.0));
        for (letter, kr, on) in [('x', &kx, io), ('p', &kv, l0), ('y', &ky, io)] {
            for i in (0..kr.len()).filter(|&i| kr[i] && on) {
                out.insert((letter, i, usize::MAX));
            }
        }
        out
    }
}

/// A sum of (negative, coefficient, is 1, factor) terms, as the writer's `sum` writes it.
fn os_sum(terms: Vec<(bool, String, bool, String)>) -> String {
    let mut out = String::new();
    for (i, (neg, cf, _, f)) in terms.iter().enumerate() {
        let body = format!("{cf}*{f}");
        out += &match (i, neg) {
            (0, false) => body,
            (0, true) => format!("0.0 - {body}"),
            (_, false) => format!(" + {body}"),
            (_, true) => format!(" - {body}"),
        };
    }
    if out.is_empty() { "0.0".into() } else { out }
}

fn lit(v: f64) -> String {
    if v < 0.0 {
        format!("({})", super::fnum(v))
    } else {
        super::fnum(v)
    }
}

/// `name + v`, or `name - |v|`, or `name` alone when v is 0.
fn plus(name: &str, v: f64) -> String {
    if v == 0.0 {
        name.to_string()
    } else if v < 0.0 {
        format!("{name} - {}", super::fnum(-v))
    } else {
        format!("{name} + {}", super::fnum(v))
    }
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

pub(super) fn write_fn(t: &mut String, head: &str, defs: &[String], outs: &[String]) {
    if defs.is_empty() {
        wln!(t, "{head} = {};", outs.join(", "));
        return;
    }
    wln!(t, "{head} = {}", outs.join(",\n    "));
    wln!(t, "with {{");
    for d in defs {
        wln!(t, "    {d}");
    }
    wln!(t, "}};");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn port(json: &str) -> PDev {
        let c = crate::load(json).unwrap();
        let idx = c.parts.iter().position(|p| port_kind(p).is_some()).unwrap();
        build_port(&c, idx, &mut 1000, &mut Vec::new(), false)
    }

    fn close_to(a: f64, b: f64, rel: f64) -> bool {
        (a - b).abs() <= rel * b.abs() + 1e-24
    }
    fn close(a: f64, b: f64) -> bool {
        close_to(a, b, 1e-9)
    }

    // Germanium makes the diffusion slope visible even at zero bias. A small IKR
    // drives 1 + 4 q2 negative when the collector junction is reverse biased.
    fn germanium(ikr: f64) -> PDev {
        port(&format!(
            r#"{{"bsc":1,"parts":[{{"id":"Q1","type":"pnp","pins":[[0,0],[10,0],[20,0]],"p":{{"is":2.43e-5,"bf":172,"nf":1.055,
            "nr":1.055,"vaf":25,"var":25,"ikf":0.143,"ikr":{ikr},"cje":1.1e-10,"vje":0.3,"tf":1.56e-7,"xtf":3,"vtf":5,
            "eg":0.67,"tnom":25}}}},{{"id":"G1","type":"gnd","pins":[[0,0]]}}],"wires":[]}}"#
        ))
    }

    #[test]
    fn bjt_diffusion_uses_the_reverse_slope_at_zero() {
        let p = germanium(0.143);
        let Src::Bjt(bjt) = &p.srcs[0].0 else { panic!() };
        let slope = der(&p.q[2], 0);
        for vbe in [-1e-10, 0.0, 1e-10] {
            let got = eval(&slope, &[vbe, -2.0]);
            let want = bjt.dk_caps(vbe, -2.0).0;
            assert!(close(got, want), "Cbe at {vbe}: {got:e} against {want:e}");
        }
    }

    #[test]
    fn bjt_base_charge_root_uses_unclipped_newton_slope() {
        let root = Rc::new(Ex::QbSqrt(var(0)));
        let slope = der(&root, 0);
        for (x, y) in [(-1.0, 1.0), (0.0, 1.0), (0.25, 0.5), (4.0, 2.0)] {
            assert_eq!(eval(&root, &[x]), y);
            assert_eq!(eval(&slope, &[x]), 0.5 / y);
        }
    }

    #[test]
    fn bjt_base_charge_fallback_keeps_the_engine_newton_slopes() {
        let p = germanium(1e-5);
        let Src::Bjt(bjt) = &p.srcs[0].0 else { panic!() };
        for vbe in [0.005, -0.01, 0.0] {
            let v = [vbe, -2.0];
            for q in &p.q {
                assert!(eval(q, &v).is_finite());
                for j in 0..2 {
                    assert!(eval(&der(q, j), &v).is_finite(), "non-finite Jacobian at {v:?}, column {j}");
                }
            }
            let [qbe, _, _, cross] = bjt.dk_charges(vbe, v[1], v[1]);
            assert!(close(eval(&p.q[2], &v), qbe));
            assert!(close(eval(&der(&p.q[2], 0), &v), bjt.dk_caps(vbe, v[1]).0));
            assert!(close(eval(&der(&p.q[2], 1), &v), cross));
        }
    }

    /// The slope of each port's charges is the capacitance the engine computes at the same junction voltages, from
    /// reverse bias through the depletion law's quadratic continuation (above FC pb) to the diffusion charge; a BJT's
    /// charges are the engine's too, its outer CJC part at the outer base, and qbe's slope in vbc its transcapacitance.
    #[test]
    fn the_charges_and_their_slopes_are_the_engines() {
        let d = port(
            r#"{"bsc":1,"parts":[{"id":"D1","type":"diode","pins":[[0,0],[10,0]],"p":{"is":2.5e-9,"n":1.8,"rs":0.5,"cjo":4e-12,"m":0.4,
            "vj":0.6,"fc":0.5,"tt":6e-9,"cjp":1e-12,"mjsw":0.3,"php":0.8}},{"id":"G1","type":"gnd","pins":[[10,0]]},
            {"id":"G2","type":"gnd","pins":[[0,0]]}],"wires":[]}"#,
        );
        assert_eq!(d.charge, vec![false, true]);
        let Src::Diode(dd) = &d.srcs[0].0 else { panic!() };
        for v in [-5.0, -0.3, 0.0, 0.2, 0.29, 0.31, 0.5, 0.7] {
            // TT times the current's slope: below -3 N Vt the diode port keeps the exponential where the engine takes
            // the reverse cubic, a few parts in 1e8 of the capacitance here
            let (got, want) = (eval(&der(&d.q[1], 0), &[v]), dd.dk_cap(v));
            assert!(close_to(got, want, 1e-6), "diode at {v}: {got:e} against {want:e}");
        }
        let t = port(
            r#"{"bsc":1,"parts":[{"id":"Q1","type":"npn","pins":[[0,0],[10,0],[20,0]],"p":{"is":1e-14,"bf":200,"vaf":80,"var":20,
            "ikf":0.05,"ikr":0.01,"cje":20e-12,"vje":0.7,"mje":0.35,"cjc":8e-12,"vjc":0.6,"mjc":0.4,"xcjc":0.6,"fc":0.5,"tf":4e-10,
            "xtf":3,"vtf":5,"itf":0.2,"tr":5e-8,"rb":10,"rc":1,"re":0.5,"mult":2}},{"id":"G1","type":"gnd","pins":[[0,0]]}],"wires":[]}"#,
        );
        assert_eq!(t.charge, vec![false, false, true, true, true]);
        // the outer part of CJC sits at the outer base: the base resistance's current is a third local voltage
        assert_eq!(t.vpairs.len(), 3);
        assert_eq!(t.vpairs[2].0, t.vpairs[2].1);
        let Src::Bjt(tt) = &t.srcs[0].0 else { panic!() };
        let rb = tt.dk().rb;
        for (vbe, vbc) in [(-1.0, -5.0), (0.0, -2.0), (0.3, -1.0), (0.36, -0.2), (0.6, -3.0), (0.72, 0.2), (0.75, 0.4), (0.8, 0.7)] {
            // the charges themselves, with 20 mA in the base resistance: vbx is vbc + rb i
            let i = 0.02;
            let [qbe, qbc, qbx, cbe_vbc] = tt.dk_charges(vbe, vbc, vbc + rb * i);
            let v = [vbe, vbc, i];
            for (a, want) in [(2, qbe), (3, qbc), (4, qbx)] {
                let got = eval(&t.q[a], &v);
                assert!(close(got, want), "BJT charge {a} at {v:?}: {got:e} against {want:e}");
            }
            // their slopes, the outer part at vbx = vbc
            let v = [vbe, vbc, 0.0];
            let (cbe, cbc) = tt.dk_caps(vbe, vbc);
            let got_be = eval(&der(&t.q[2], 0), &v);
            let got_be_vbc = eval(&der(&t.q[2], 1), &v);
            let got_bc = eval(&der(&t.q[3], 1), &v) + eval(&der(&t.q[4], 1), &v);
            assert!(close(got_be, cbe), "BJT C_be at {v:?}: {got_be:e} against {cbe:e}");
            assert!(close(got_be_vbc, cbe_vbc), "BJT d qbe / d vbc at {v:?}: {got_be_vbc:e} against {cbe_vbc:e}");
            assert!(close(got_bc, cbc), "BJT C_bc at {v:?}: {got_bc:e} against {cbc:e}");
        }
        let j = port(
            r#"{"bsc":1,"parts":[{"id":"J1","type":"njf","pins":[[0,0],[10,0],[20,0]],"p":{"vto":-2,"beta":1e-3,"cgs":3e-12,
            "cgd":1.5e-12,"pb":0.9,"fc":0.5,"rs":20,"rd":30}},{"id":"G1","type":"gnd","pins":[[0,0]]}],"wires":[]}"#,
        );
        assert_eq!(j.charge, vec![false, false, true, true]);
        let Src::Jfet(jj) = &j.srcs[0].0 else { panic!() };
        for (vgs, vgd) in [(-4.0, -10.0), (-1.0, -0.2), (0.3, 0.44), (0.46, 0.6)] {
            let v = [vgs, vgd];
            let (cgs, cgd) = jj.dk_caps(vgs, vgd);
            let (got_gs, got_gd) = (eval(&der(&j.q[2], 0), &v), eval(&der(&j.q[3], 1), &v));
            assert!(close(got_gs, cgs) && close(got_gd, cgd), "JFET at {v:?}: ({got_gs:e}, {got_gd:e}) against ({cgs:e}, {cgd:e})");
        }
    }

    /// The bound start brackets the answer of `v + R i(v) + Rq qc(v) = p` on one diode port (a diode, two unequal
    /// diodes both ways, a zener breaking down at 5.1 V with its charges), from 10 ohms to 10 Mohms, with no charge
    /// current and with the trapezoidal rule's at 48 kHz, and p from 1 uV to 3 kV either way: the answer, found by
    /// bisection on the port's own current, lies in [lo, hi]. Newton from the start, kept in the bracket, reaches it
    /// within 1e-12 V in at most 8 steps everywhere, however far p drives the port.
    #[test]
    fn the_bound_start_brackets_the_answer() {
        let one = |id: &str, a: i32, k: i32, p: &str| format!(r#"{{"id":"{id}","type":"diode","pins":[[{a},0],[{k},0]],"p":{{{p}}}}}"#);
        let circuit = |parts: Vec<String>| format!(r#"{{"bsc":1,"parts":[{},{{"id":"G1","type":"gnd","pins":[[10,0]]}},{{"id":"R1","type":"res","pins":[[0,0],[0,10]],"p":{{"r":1000}}}},{{"id":"G2","type":"gnd","pins":[[0,10]]}}],"wires":[]}}"#, parts.join(","));
        let build_all = |json: &str| -> Vec<PDev> {
            let c = crate::load(json).unwrap();
            let devs = (0..c.parts.len()).filter(|&i| port_kind(&c.parts[i]).is_some()).map(|i| build_port(&c, i, &mut 1000, &mut Vec::new(), false)).collect();
            merge_diodes(devs)
        };
        let ports = [
            ("diode", circuit(vec![one("D1", 0, 10, r#""is":1e-14,"n":1"#)])),
            ("pair", circuit(vec![one("D1", 0, 10, r#""is":2.5e-9,"n":1.8"#), one("D2", 10, 0, r#""is":1e-14,"n":1"#)])),
            ("zener", circuit(vec![one("D1", 0, 10, r#""is":1e-14,"n":1,"bv":5.1,"nbv":1.5,"cjo":4e-11,"m":0.4,"vj":0.7,"tt":5e-9"#)])),
        ];
        let mut most = 0;
        for (name, json) in ports {
            let devs = build_all(&json);
            assert_eq!(devs.len(), 1, "{name}");
            let d = &devs[0];
            let ds: Vec<PortDiode> = d
                .srcs
                .iter()
                .map(|(s, o)| match s {
                    Src::Diode(x) => {
                        let m = x.dk();
                        PortDiode { id: String::new(), is: m.is, vte: m.vte, bv: m.bv, vtb: m.vtebrk, o: *o }
                    }
                    _ => panic!("{name}: a diode port"),
                })
                .collect();
            let b = BoundPort::of(&ds);
            let (iq, diq) = (|v: f64| eval(&d.q[0], &[v]), |v: f64| eval(&der(&d.q[0], 0), &[v]));
            let charge = d.q.len() > 1;
            let (qc, dqc) = (|v: f64| if charge { eval(&d.q[1], &[v]) } else { 0.0 }, |v: f64| if charge { eval(&der(&d.q[1], 0), &[v]) } else { 0.0 });
            for r in [10.0, 1e3, 1e5, 1e7] {
                for rq in [0.0, 2.0 * 48_000.0 * r] {
                    let g = |p: f64, v: f64| v - p + r * iq(v) + rq * qc(v);
                    for e in -6..=3 {
                        for m in [1.0, 3.0] {
                            for p in [m * 10f64.cr_powi(e), -m * 10f64.cr_powi(e)] {
                                let (v0, lo, hi) = b.at(p, -r);
                                assert_eq!(v0, if p >= 0.0 { hi } else { lo }, "{name}: the start is the end away from 0");
                                // the answer by bisection between -|p| - 10 and |p| + 10
                                let (mut a, mut z) = (-p.abs() - 10.0, p.abs() + 10.0);
                                loop {
                                    let mid = 0.5 * (a + z);
                                    if mid <= a || mid >= z {
                                        break;
                                    }
                                    if g(p, mid) > 0.0 {
                                        z = mid;
                                    } else {
                                        a = mid;
                                    }
                                }
                                let vs = 0.5 * (a + z);
                                assert!(lo - 1e-12 <= vs && vs <= hi + 1e-12, "{name}, R {r}, Rq {rq}, p {p}: {vs} outside [{lo}, {hi}]");
                                // Newton from the start, in the bracket
                                let (mut v, mut br) = (v0, (lo, hi));
                                let mut steps = 0;
                                while (v - vs).abs() > 1e-12 * vs.abs().max(1.0) {
                                    let gv = g(p, v);
                                    let d = gv / (1.0 + r * diq(v) + rq * dqc(v));
                                    if gv > 0.0 {
                                        br.1 = v;
                                    } else {
                                        br.0 = v;
                                    }
                                    let vn = v - d;
                                    v = if vn < br.0 || vn > br.1 { 0.5 * (br.0 + br.1) } else { vn };
                                    steps += 1;
                                    assert!(steps <= 8, "{name}, R {r}, Rq {rq}, p {p}: {v} after {steps} steps, the answer {vs}");
                                }
                                most = most.max(steps);
                            }
                        }
                    }
                }
            }
        }
        eprintln!("the most Newton steps from the bound: {most}");
    }
}
