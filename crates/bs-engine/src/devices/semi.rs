//! Semiconductor models: diode, LED, BJT (Gummel-Poon), MOSFET (levels 1, 2
//! and 3), JFET, IGBT (behavioural).
//!
//! The diode, BJT, MOSFET and JFET equations, default values, temperature
//! scaling, limiting and convergence tests are ported from ngspice
//! (BSD-3-Clause, src/spicelib/devices/{dio,bjt,mos1,mos2,mos3,jfet};
//! Copyright 1990 Regents of the University of California, authors
//! T. Quarles, K. Kundert, A. Vladimirescu et al.; later modifications by
//! P. Nenzi, D. Warning, A. Buermen and the ngspice team) so a vendor `.model`
//! card gives the same result here as in ngspice. Each function names the
//! ngspice file and function it follows.
//!
//! Parameters are read with their ngspice (lower case) names and aliases;
//! `temp` / `dtemp` are the instance temperature in °C (default 27 °C, the
//! ngspice default circuit temperature) and `tnom` the model's measurement
//! temperature.

use crate::math::CrMath as _;
use crate::circuit::Part;

mod bjt;
pub mod bsim3;
mod datasheet;
mod diode;
mod jfet;
mod mos;
mod vdmos;

pub use bjt::{Bjt, BjtModel, PreBias};
pub use diode::{Diode, DiodeModel};
pub use jfet::{Jfet, JfetModel};
pub use mos::{Mos, MosModel};
pub use vdmos::{Vdmos, VdmosModel};

/// `nmos` / `pmos` parts: the VDMOS power model when the part is a VDMOS
/// (`variant: "vdmos"` or `vdmos: 1`), else the level 1/2/3 MOSFET.
pub fn is_vdmos(p: &Part) -> bool {
    p.variant.as_deref() == Some("vdmos") || p.num("vdmos", 0.0) != 0.0
}

pub fn mosfet(p: &Part) -> Box<dyn Device> {
    if is_vdmos(p) {
        Box::new(Vdmos::new(p))
    } else if bsim3::is_bsim3(p) {
        Box::new(bsim3::Bsim3::new(p))
    } else {
        Box::new(Mos::new(p))
    }
}

use crate::device::Device;
use crate::engine::{AcceptCtx, LoadCtx, Setup, States};
use crate::num::VT;

pub(crate) const E: f64 = std::f64::consts::E;
pub(crate) const ROOT2: f64 = std::f64::consts::SQRT_2;
const MAX_EXP_ARG: f64 = 709.0;

/// ngspice const.h
pub(crate) const CHARGE: f64 = 1.6021766208e-19;
pub(crate) const BOLTZ: f64 = 1.38064852e-23;
pub(crate) const KOQ: f64 = BOLTZ / CHARGE;
pub(crate) const CTOK: f64 = 273.15;
pub(crate) const REFTEMP: f64 = 27.0 + CTOK;
/// ngspice cktinit.c CKTepsmin
pub(crate) const EPSMIN: f64 = 1e-28;

#[inline]
pub(crate) fn exp_c(x: f64) -> f64 {
    x.min(MAX_EXP_ARG).cr_exp()
}

/// Model / instance parameters of a part by ngspice name (case-insensitive),
/// with "given" semantics: `get` is `None` when the parameter is absent.
pub(crate) struct Pr {
    kv: Vec<(String, f64)>,
}

impl Pr {
    pub fn new(p: &Part) -> Pr {
        let mut kv = Vec::with_capacity(p.p.len());
        for k in p.p.keys() {
            if !p.has(k) {
                continue;
            }
            let v = p.num(k, f64::NAN);
            if v.is_nan() {
                continue;
            }
            kv.push((k.to_ascii_lowercase(), v));
        }
        let mut pr = Pr { kv };
        // datasheet figures (an LED's Vf at a test current, a MOSFET's Rds(on)) that set parameters not given
        datasheet::solve(p, &mut pr);
        pr
    }
    /// First of `keys` that is given (ngspice aliases share one parameter).
    pub fn get(&self, keys: &[&str]) -> Option<f64> {
        for k in keys {
            if let Some((_, v)) = self.kv.iter().find(|(n, _)| n == k) {
                return Some(*v);
            }
        }
        None
    }
    pub fn or(&self, keys: &[&str], d: f64) -> f64 {
        self.get(keys).unwrap_or(d)
    }
}

// ---------------------------------------------------------------- IGBT (behavioural)

/// IGBT: an n-MOSFET (vth, kp) in series with a collector diode that sets
/// the saturation knee (about vce_sat at rated current).
pub struct Igbt {
    mos: Mos,
    dio: Diode,
    mid: usize,
    n: [usize; 3],
    /// co-packed freewheel diode, emitter to collector (`fwd` = 1)
    dfwd: Option<Diode>,
    /// current tail at turn-off (`tf` > 0)
    tail: Option<Tail>,
    /// collector-emitter capacitance from the datasheet Coes (F) and its integration state
    cce: Option<(crate::device::Cap2, f64)>,
    /// gate-collector (Miller) capacitance Cres, on the outer collector pin: on the inner node an off IGBT, whose collector
    /// diode carries no current, left it floating and the gate saw Cies - Cres (beta W1-21)
    cgc: Option<(crate::device::Cap2, f64)>,
    /// every key but the temperature and the thermal ones, as built: a self-heating part takes a new `temp` in place only
    sig: String,
}

/// The part's keys without `temp` and the self-heating ones, as text (what an in-place temperature update must not change).
fn igbt_sig(p: &Part) -> String {
    let mut k: Vec<(&String, &serde_json::Value)> = p.p.iter().filter(|(k, _)| !matches!(k.as_str(), "temp" | "rth_ja" | "rth_jc" | "rth_ca" | "cth" | "tamb")).collect();
    k.sort_by(|a, b| a.0.cmp(b.0));
    format!("{:?}{:?}", p.variant, k)
}

/// The tail of an IGBT: the channel current low-passed with time constant `tf` (the minority charge of the wide base);
/// when the channel turns off the filtered current is still there and `frac` of what is left over the channel current keeps
/// flowing collector to emitter. Explicit in the accepted history (one step late), so `load` stays a pure function.
struct Tail {
    tf: f64,
    frac: f64,
    s: f64,
    i_prev: f64,
    t_prev: f64,
    g: crate::device::G2,
    last: f64,
}
impl Tail {
    /// the tail current at time t when the channel carries `i` at the end of the step (`s` is the filtered current of the
    /// last accepted point, which decays towards `i` with `tf`)
    fn now(&self, t: f64, i: f64) -> f64 {
        let dt = (t - self.t_prev).max(0.0);
        self.frac * ((self.s - i) * (-dt / self.tf).cr_exp()).max(0.0)
    }
}

/// The co-packed diode of an IGBT (`fwd` = 1): IS from its Vf at If (`fwd_vf` 1.5 V, `fwd_if` 1 A) with N 1.2 (`fwd_n`),
/// series `fwd_rs` (0.01 ohm) and transit time `fwd_tt` (0, the reverse recovery).
pub fn igbt_fwd_diode(p: &Part) -> Option<DiodeModel> {
    if p.num("fwd", 0.0) == 0.0 {
        return None;
    }
    let (vf, it, rs, n) = (p.num("fwd_vf", 1.5), p.num("fwd_if", 1.0), p.num("fwd_rs", 0.01), p.num("fwd_n", 1.2));
    let vj = (vf - it * rs).max(0.05);
    let is = it / ((vj / (n * KOQ * REFTEMP)).cr_exp() - 1.0);
    Some(DiodeModel::simple_rs(is, n, rs, p.num("fwd_tt", 0.0)))
}

/// The IGBT as the engine builds it (Igbt::new) and the ngspice export writes it: a diode from the collector to an inner
/// node, then a level-1 NMOS from that node (gate, emitter, bulk on the emitter) with the IGBT's vth, kp and gate caps.
pub fn igbt_mos_part(p: &Part) -> Part {
    let mut q = p.clone();
    q.kind = "nmos".into();
    q.variant = None;
    // only the IGBT's own MOS parameters (its other keys are not MOSFET parameters)
    q.p = serde_json::Map::new();
    for k in ["cgs", "cgd"] {
        if let Some(v) = p.p.get(k) {
            q.p.insert(k.into(), v.clone());
        }
    }
    // datasheet capacitances at the stated Vce, as fixed values: Cres = Cgd, Cies = Cgs + Cgd, Coes = Cce + Cgd
    // (the datasheet figures replace cgs / cgd: a placed IGBT carries preset cgs / cgd, which made Cies and Cres do nothing)
    let (cgs, cgd, _) = igbt_caps(p);
    let ds = p.num("cies", 0.0) > 0.0 || p.num("cres", 0.0) > 0.0;
    // the channel follows the part's temperature: the junction temperature of a self-heating IGBT, else its own `temp` or
    // the circuit temperature (`sim.temp`, temperature.rs); the ngspice export carries `.temp` for the same deck
    if p.has("temp") {
        q.p.insert("temp".into(), p.p["temp"].clone());
    }
    for (k, v) in [("cgs", cgs), ("cgd", cgd)] {
        if !p.has(k) || ds {
            if v > 0.0 {
                q.p.insert(k.into(), serde_json::json!(v));
            } else {
                q.p.remove(k);
            }
        }
    }
    // Cres sits from the gate to the outer collector (Igbt `cgc`, igbt_caps().1), not to the MOSFET's drain
    q.p.remove("cgd");
    q.p.insert("vto".into(), serde_json::json!(p.num("vth", 5.0)));
    q.p.insert("kp".into(), serde_json::json!(p.num("kp", 1.0)));
    q.p.insert("lambda".into(), serde_json::json!(0.001));
    q
}
/// `(cgs, cgd, cce)` of an IGBT: from the datasheet `cies`, `coes`, `cres` when they are given (Cres = Cgd,
/// Cies = Cgs + Cgd, Coes = Cce + Cgd), else the given `cgs`, `cgd`; `cce` (collector to emitter) is only ever from
/// `coes`. The datasheet figures win because every placed IGBT carries preset `cgs` / `cgd` (900 pF / 200 pF): with
/// those winning, Cies 1 nF and Cres 20 pF entered from a datasheet gave Ciss 1.1 nF, Crss 200 pF and no Coss at all.
pub fn igbt_caps(p: &Part) -> (f64, f64, f64) {
    let (cres, cies) = (p.num("cres", 0.0), p.num("cies", 0.0));
    let cgd = if cres > 0.0 { cres } else if p.has("cgd") { p.num("cgd", 0.0) } else { 0.0 };
    let cgs = if cies > 0.0 { (cies - cgd).max(0.0) } else if p.has("cgs") { p.num("cgs", 0.0) } else { 0.0 };
    let cce = (p.num("coes", 0.0) - cgd).max(0.0);
    (cgs, cgd, cce)
}

/// Gate voltage the datasheet states Vce(sat) at (15 V, the usual test condition).
pub const IGBT_VGE_SAT: f64 = 15.0;
/// The collector diode of the IGBT (see igbt_mos_part): IS 1 pA, n from vce_sat (about 0.7 V at 1 A).
pub fn igbt_diode(p: &Part) -> DiodeModel {
    let vce = p.num("vce_sat", 1.5).max(0.3);
    let (rce, ic) = (p.num("rce", 0.0), p.num("ic_vce", 1.0));
    if rce == 0.0 && ic == 1.0 {
        let n = (vce * 0.6 / (VT * (1.0f64 / 1e-12).cr_ln())).max(0.5);
        return DiodeModel::simple(1e-12, n);
    }
    // on-state slope: Vce(sat) is given at the collector current `ic_vce` with the gate at 15 V, `rce` of it is a series
    // resistance, the channel of the level-1 NMOS (vth, kp, lambda 0.001) drops its triode voltage at that current, and the
    // rest sets the diode's knee, so the model passes the datasheet point (beta W1-20: the channel drop was left out)
    let ic = ic.max(1e-9);
    let vch = igbt_channel_drop(p.num("vth", 5.0), p.num("kp", 1.0), ic);
    let n = ((vce - ic * rce - vch).max(0.2) / (VT * (ic / 1e-12).cr_ln())).max(0.5);
    DiodeModel::simple_rs(1e-12, n, rce.max(0.0), 0.0)
}
/// Drain voltage of the IGBT's level-1 channel carrying `ic` at Vge = IGBT_VGE_SAT: the triode root of
/// ic = kp (vov vds - vds^2 / 2) (1 + 0.001 vds), vov the overdrive (the saturation voltage vov when the channel cannot carry ic).
pub fn igbt_channel_drop(vth: f64, kp: f64, ic: f64) -> f64 {
    let vov = IGBT_VGE_SAT - vth;
    if vov <= 0.0 || kp <= 0.0 {
        return 0.0;
    }
    let f = |v: f64| kp * (vov * v - 0.5 * v * v) * (1.0 + 0.001 * v) - ic;
    if f(vov) <= 0.0 {
        return vov;
    }
    let (mut lo, mut hi) = (0.0, vov);
    for _ in 0..100 {
        let m = 0.5 * (lo + hi);
        if f(m) > 0.0 {
            hi = m;
        } else {
            lo = m;
        }
    }
    0.5 * (lo + hi)
}

impl Igbt {
    pub fn new(p: &Part) -> Igbt {
        let q = igbt_mos_part(p);
        let mos = Mos::new(&q);
        let mut dio = Diode::with_model(p.nets[0], p.nets[0], igbt_diode(p), false);
        let mut dfwd = igbt_fwd_diode(p).map(|m| Diode::with_model(p.nets[2], p.nets[0], m, false));
        if p.has("temp") {
            let t = p.num("temp", 27.0);
            dio.set_temp_c(t);
            if let Some(d) = dfwd.as_mut() {
                d.set_temp_c(t);
            }
        }
        let tf = p.num("tf", 0.0);
        let tail = (tf > 0.0).then(|| Tail { tf, frac: p.num("tail_frac", 0.2).clamp(0.0, 1.0), s: 0.0, i_prev: 0.0, t_prev: 0.0, g: Default::default(), last: 0.0 });
        let (_, cgd, cce) = igbt_caps(p);
        let cce = Some(cce).filter(|c| *c > 0.0).map(|c| (Default::default(), c));
        let cgc = Some(cgd).filter(|c| *c > 0.0).map(|c| (Default::default(), c));
        Igbt { mos, dio, mid: 0, n: [p.nets[0], p.nets[1], p.nets[2]], dfwd, tail, cce, cgc, sig: igbt_sig(p) }
    }
}
impl Device for Igbt {
    fn setup(&mut self, s: &mut Setup) {
        self.mid = s.internal("collector'");
        self.dio.set_nodes(self.n[0], self.mid);
        self.dio.setup(s);
        self.mos.set_nodes([self.mid, self.n[1], self.n[2], self.n[2]]);
        self.mos.setup(s);
        if let Some(d) = self.dfwd.as_mut() {
            d.set_nodes(self.n[2], self.n[0]);
            d.setup(s);
        }
        if let Some(t) = self.tail.as_mut() {
            t.g = crate::device::G2::new(s, self.n[0], self.n[2]);
        }
        if let Some((c, _)) = self.cce.as_mut() {
            *c = crate::device::Cap2::new(s, self.n[0], self.n[2]);
        }
        if let Some((c, _)) = self.cgc.as_mut() {
            *c = crate::device::Cap2::new(s, self.n[1], self.n[0]);
        }
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        self.dio.load(cx);
        self.mos.load(cx);
        if let Some(d) = self.dfwd.as_mut() {
            d.load(cx);
        }
        if let Some((c, v)) = self.cce.as_ref() {
            c.load(cx, *v);
        }
        if let Some((c, v)) = self.cgc.as_ref() {
            c.load(cx, *v);
        }
        if let Some(t) = self.tail.as_mut() {
            t.last = if cx.dc() { 0.0 } else { t.now(cx.t, self.mos.drain_current(cx.x)) };
            if t.last != 0.0 {
                t.g.current(cx, t.last);
            }
        }
    }
    fn set_temp(&mut self, tc: f64) -> bool {
        if !self.mos.set_temp(tc) {
            return false;
        }
        self.dio.set_temp_c(tc);
        if let Some(d) = self.dfwd.as_mut() {
            d.set_temp_c(tc);
        }
        true
    }
    /// Only a new junction temperature (self-heating) is taken in place: any other edit rebuilds, as it always did.
    fn update(&mut self, p: &Part) -> Result<bool, crate::diag::Diag> {
        if !super::selfheat::wants(p) || igbt_sig(p) != self.sig || !p.has("temp") {
            return Ok(false);
        }
        if !self.mos.update(&igbt_mos_part(p))? {
            return Ok(false);
        }
        let t = p.num("temp", 27.0);
        self.dio.set_temp_c(t);
        if let Some(d) = self.dfwd.as_mut() {
            d.set_temp_c(t);
        }
        Ok(true)
    }
    fn converged(&self, x: &[f64]) -> bool {
        self.dio.converged(x) && self.mos.converged(x) && self.dfwd.as_ref().is_none_or(|d| d.converged(x))
    }
    fn accept(&mut self, a: &AcceptCtx) -> bool {
        if let Some(t) = self.tail.as_mut() {
            let i = self.mos.drain_current(a.x);
            let dt = a.t - t.t_prev;
            t.s = if a.dc || dt <= 0.0 { i } else { i + (t.s - i) * (-dt / t.tf).cr_exp() };
            t.i_prev = i;
            t.t_prev = a.t;
        }
        false
    }
    fn pin_currents(&self, x: &[f64], st: &States, out: &mut [f64]) {
        let mut o = [0.0; 4];
        self.mos.pin_currents(x, st, &mut o[..3]);
        let mut od = [0.0; 2];
        self.dio.pin_currents(x, st, &mut od);
        out[0] = od[0];
        out[1] = o[1];
        out[2] = o[2];
        if let Some(d) = self.dfwd.as_ref() {
            let mut of = [0.0; 2];
            d.pin_currents(x, st, &mut of);
            out[2] += of[0];
            out[0] += of[1];
        }
        if let Some(t) = self.tail.as_ref() {
            out[0] += t.last;
            out[2] -= t.last;
        }
        if let Some((c, _)) = self.cce.as_ref() {
            let i = c.current(st);
            out[0] += i;
            out[2] -= i;
        }
        if let Some((c, _)) = self.cgc.as_ref() {
            let i = c.current(st);
            out[1] += i;
            out[0] -= i;
        }
    }
}

// ---------------------------------------------------------------- Faust export (export_faust::dk)

/// A junction diode as the Faust export's nodal DK method sees it: the junction current
/// `is (exp(v / vte) - 1) - is exp(-(bv + v) / vtebrk) + gmin v` at the device temperature, behind `rs`. `ignored`
/// names the model features the export leaves out (they change the current only where they matter: recombination,
/// high injection, tunnelling, a sidewall with its own emission coefficient, soft reverse recovery).
#[derive(Clone, Debug)]
pub struct DiodeDk {
    /// anode, cathode (nets)
    pub a: usize,
    pub k: usize,
    pub is: f64,
    pub vte: f64,
    pub bv: Option<f64>,
    pub vtebrk: f64,
    pub rs: f64,
    /// the charge: TT times the current, the junction's depletion charge and the sidewall's
    pub tt: f64,
    pub dep: DepQ,
    pub depsw: DepQ,
    pub ignored: Vec<&'static str>,
}

/// A depletion charge as the engine (and ngspice) computes it, at the device temperature: below `fcv` (FC times the
/// built-in potential `pb`) `pb cz (1 - (1 - v / pb)^(1 - m)) / (1 - m)`, and above it the quadratic
/// `cz f1 + cz / f2 (f3 (v - fcv) + m / (2 pb) (v^2 - fcv^2))`, which meets it with its slope. `cz` 0: no charge.
#[derive(Clone, Copy, Debug, Default)]
pub struct DepQ {
    pub cz: f64,
    pub pb: f64,
    pub m: f64,
    pub fcv: f64,
    pub f1: f64,
    pub f2: f64,
    pub f3: f64,
}

/// A Gummel-Poon BJT as the Faust export sees it: the junction currents at the device temperature (IS, BF, BR, NF,
/// NR, ISE, NE, ISC, NC, VAF, VAR, IKF, IKR) behind RB (with RBM and IRB), RC and RE, all in the npn sense (`pnp` flips every voltage
/// and current), already multiplied by the instance multiplier.
#[derive(Clone, Debug)]
pub struct BjtDk {
    /// collector, base, emitter (nets)
    pub c: usize,
    pub b: usize,
    pub e: usize,
    pub pnp: bool,
    pub is_be: f64,
    pub is_bc: f64,
    pub vtf: f64,
    pub vtr: f64,
    pub ise: f64,
    pub vte: f64,
    pub isc: f64,
    pub vtc: f64,
    pub bf: f64,
    pub br: f64,
    pub inv_vaf: f64,
    pub inv_var: f64,
    pub inv_ikf: f64,
    pub inv_ikr: f64,
    /// the base resistance at zero bias (RB)
    pub rb: f64,
    pub rc: f64,
    pub re: f64,
    /// the base resistance depends on the bias: it falls from `rb` towards `rbm` with the base current (`irb`
    /// nonzero) or with qb (`irb` zero), as bjtload.c computes rbb
    pub rb_var: bool,
    pub rbm: f64,
    pub irb: f64,
    /// the charges of bjtload.c: base-emitter `tf` times the forward current (with XTF, VTF as `ovtf` = 1 / (1.44
    /// VTF), ITF) plus `be`; base-collector `tr` times the reverse current plus `bc`; and `bx`, the part (1 - XCJC)
    /// of CJC from the outer base
    pub tf: f64,
    pub xtf: f64,
    pub ovtf: f64,
    pub itf: f64,
    pub tr: f64,
    pub be: DepQ,
    pub bc: DepQ,
    pub bx: DepQ,
    pub ignored: Vec<&'static str>,
}

/// A JFET as the Faust export sees it: the gate diodes and the drain current of jfetload.c (Sydney University form,
/// with B) at the device temperature, in the n-channel sense (`pjf` flips every voltage and current), behind RD and
/// RS, already multiplied by area and instance multiplier.
#[derive(Clone, Debug)]
pub struct JfetDk {
    /// drain, gate, source (nets)
    pub d: usize,
    pub g: usize,
    pub s: usize,
    pub pjf: bool,
    pub is: f64,
    pub vtn: f64,
    pub vto: f64,
    pub beta: f64,
    pub lambda: f64,
    pub b: f64,
    pub bfac: f64,
    pub rd: f64,
    pub rs: f64,
    /// the gate-source and gate-drain depletion charges
    pub gs: DepQ,
    pub gd: DepQ,
}
