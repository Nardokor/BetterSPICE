//! Passive parts: res, pot, cap, ind, xfmr, switch, vswitch, fuse, gnd (and the isolated-ground barrier).

use crate::math::CrMath as _;
use crate::circuit::Part;
use crate::device::{Cap2, Device, Keep, G2, Vccs};
use crate::devices::ext::common::Coil;
use crate::diag::{codes, Diag};
use crate::engine::{AcceptCtx, LoadCtx, Setup, States};
use crate::num::smoothstep;

/// `(state, new / old)` for a value `key` that scales a stored charge or flux (see `Device::keep_on_update`).
fn scale_of(old: &Part, new: &Part, key: &str, def: f64) -> Option<f64> {
    let (o, n) = (old.num(key, def), new.num(key, def));
    (o > 0.0 && n > 0.0 && o.is_finite() && n.is_finite() && o != n).then(|| n / o)
}

pub struct Gnd;
impl Device for Gnd {
    fn setup(&mut self, _s: &mut Setup) {}
    fn load(&mut self, _cx: &mut LoadCtx) {}
    fn pin_currents(&self, _x: &[f64], _st: &States, out: &mut [f64]) {
        out.iter_mut().for_each(|v| *v = 0.0);
    }
    /// Nothing to update in place, unless the symbol now carries its domain's barrier ([`IsoGnd`]).
    fn update(&mut self, p: &Part) -> Result<bool, Diag> {
        Ok(!p.has("_iso"))
    }
}

/// First symbol of an isolated ground domain (`_iso` set by the netlister): the isolation barrier, `r_iso`
/// in parallel with `c_iso`, from the domain's net to the main ground. Other ground symbols are [`Gnd`].
pub struct IsoGnd {
    a: usize,
    r: f64,
    c: f64,
    g: G2,
    cap: Cap2,
}
impl IsoGnd {
    pub fn new(p: &Part) -> IsoGnd {
        IsoGnd { a: p.nets[0], r: p.num("r_iso", crate::circuit::ISO_R_DEFAULT).max(1e-3), c: p.num("c_iso", crate::circuit::ISO_C_DEFAULT).max(0.0), g: G2::default(), cap: Cap2::default() }
    }
}
impl Device for IsoGnd {
    fn setup(&mut self, s: &mut Setup) {
        self.g = G2::new(s, self.a, 0);
        if self.c > 0.0 {
            self.cap = Cap2::new(s, self.a, 0);
        }
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        self.g.conductance(cx, 1.0 / self.r);
        if self.c > 0.0 {
            self.cap.load(cx, self.c);
        }
    }
    fn pin_currents(&self, x: &[f64], st: &States, out: &mut [f64]) {
        out[0] = self.g.v(x) / self.r + if self.c > 0.0 { self.cap.current(st) } else { 0.0 };
    }
    fn update(&mut self, p: &Part) -> Result<bool, Diag> {
        let c = p.num("c_iso", crate::circuit::ISO_C_DEFAULT).max(0.0);
        if (c > 0.0) != (self.c > 0.0) || !p.has("_iso") {
            return Ok(false);
        }
        self.r = p.num("r_iso", crate::circuit::ISO_R_DEFAULT).max(1e-3);
        self.c = c;
        Ok(true)
    }
    fn keep_on_update(&self, old: &Part, new: &Part, _x: &[f64]) -> Vec<Keep> {
        let d = crate::circuit::ISO_C_DEFAULT;
        if self.c > 0.0 { scale_of(old, new, "c_iso", d).map(|r| Keep::Scale(self.cap.st, r)).into_iter().collect() } else { Vec::new() }
    }
}

pub struct Res {
    a: usize,
    b: usize,
    r: f64,
    g2: G2,
}
impl Res {
    pub fn new(p: &Part) -> Res {
        Res { a: p.nets[0], b: p.nets[1], r: p.num("r", 1000.0).max(1e-9), g2: G2::default() }
    }
}
impl Device for Res {
    fn setup(&mut self, s: &mut Setup) {
        self.g2 = G2::new(s, self.a, self.b);
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        self.g2.conductance(cx, 1.0 / self.r);
    }
    fn noise(&self, _x: &[f64], out: &mut Vec<crate::noise::NoiseSrc>) {
        out.push(crate::noise::NoiseSrc::thermal("thermal", self.a, self.b, 1.0 / self.r, crate::noise::T_NOM));
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        let i = self.g2.v(x) / self.r;
        out[0] = i;
        out[1] = -i;
    }
    fn update(&mut self, p: &Part) -> Result<bool, Diag> {
        if super::passive_x::res_wants(p) {
            return Ok(false); // a coefficient or parasitic was added: passive_x::ResX
        }
        self.r = p.num("r", 1000.0).max(1e-9);
        Ok(true)
    }
}

pub struct Pot {
    n: [usize; 3],
    r: f64,
    pos: f64,
    /// 1 = log (audio, A), 2 = reverse log (C): DEVICES_EXT B1.
    taper: u8,
    r_end: f64,
    g1: G2,
    g2: G2,
}

/// Wiper resistances (a - wiper, wiper - b) of a pot of total `r` with the slider at `pos`.
/// `variant` selects the taper (`log`: (10^(2 pos) - 1) / 99, `rlog`: 1 - log(1 - pos), else linear);
/// `r_end` is added to both sides. Shared with the SPICE export.
pub fn pot_split(variant: Option<&str>, r: f64, pos: f64, r_end: f64) -> (f64, f64) {
    let pos = pos.clamp(0.0, 1.0);
    let log = |x: f64| (10f64.cr_powf(2.0 * x) - 1.0) / 99.0;
    let f = match variant {
        Some("log") => log(pos),
        Some("rlog") => 1.0 - log(1.0 - pos),
        _ => pos,
    };
    ((r * f + r_end).max(1e-3), (r * (1.0 - f) + r_end).max(1e-3))
}

impl Pot {
    pub fn new(p: &Part) -> Pot {
        let mut pot = Pot { n: [p.nets[0], p.nets[1], p.nets[2]], r: p.num("r", 1e4), pos: p.num("pos", 0.5).clamp(0.0, 1.0), taper: 0, r_end: 0.0, g1: G2::default(), g2: G2::default() };
        pot.read_taper(p);
        pot
    }
    fn read_taper(&mut self, p: &Part) {
        self.taper = match p.variant.as_deref() {
            Some("log") => 1,
            Some("rlog") => 2,
            _ => 0,
        };
        // DEVICES_EXT B1: end resistance 0.5 % of r on each side, like pot_dual
        self.r_end = p.num("r_end", 0.005 * self.r).max(0.0);
    }
    fn rs(&self) -> (f64, f64) {
        let v = match self.taper {
            1 => Some("log"),
            2 => Some("rlog"),
            _ => None,
        };
        pot_split(v, self.r, self.pos, self.r_end)
    }
}
impl Device for Pot {
    fn setup(&mut self, s: &mut Setup) {
        self.g1 = G2::new(s, self.n[0], self.n[2]);
        self.g2 = G2::new(s, self.n[2], self.n[1]);
    }
    fn noise(&self, _x: &[f64], out: &mut Vec<crate::noise::NoiseSrc>) {
        let (r1, r2) = self.rs();
        out.push(crate::noise::NoiseSrc::thermal("thermal a", self.n[0], self.n[2], 1.0 / r1, crate::noise::T_NOM));
        out.push(crate::noise::NoiseSrc::thermal("thermal b", self.n[2], self.n[1], 1.0 / r2, crate::noise::T_NOM));
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        let (r1, r2) = self.rs();
        self.g1.conductance(cx, 1.0 / r1);
        self.g2.conductance(cx, 1.0 / r2);
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        let (r1, r2) = self.rs();
        let i1 = self.g1.v(x) / r1;
        let i2 = self.g2.v(x) / r2;
        out[0] = i1;
        out[1] = -i2;
        out[2] = i2 - i1;
    }
    fn update(&mut self, p: &Part) -> Result<bool, Diag> {
        self.r = p.num("r", 1e4);
        self.pos = p.num("pos", 0.5).clamp(0.0, 1.0);
        self.read_taper(p);
        Ok(true)
    }
    fn ui_state(&self, _x: &[f64]) -> f64 {
        self.pos
    }
}

/// Capacitor with optional ESR and ESL (internal nodes: pin a - ESL - ESR - C - pin b) and initial condition.
pub struct Cap {
    a: usize,
    b: usize,
    c: f64,
    esr: f64,
    esl: f64,
    ic: Option<f64>,
    mid: usize,
    /// node the capacitor's upper plate sits on (after ESL and ESR)
    top: usize,
    coil: Coil,
    cap: Cap2,
    resr: G2,
    // ic: branch forcing the voltage in DC
    br: usize,
    h_ba: usize,
    h_bb: usize,
    h_ab: usize,
    h_bra: usize,
    h_brb: usize,
    h_brbr: usize,
    st: usize,
}
impl Cap {
    pub fn new(p: &Part) -> Cap {
        let ic = if p.has("ic") { Some(p.num("ic", 0.0)) } else { None };
        Cap {
            a: p.nets[0],
            b: p.nets[1],
            c: super::passive_x::cap_value(p),
            esr: p.num("esr", 0.0),
            esl: p.num("esl", 0.0),
            ic,
            mid: 0,
            top: 0,
            coil: Coil::default(),
            cap: Cap2::default(),
            resr: G2::default(),
            br: 0,
            h_ba: 0,
            h_bb: 0,
            h_ab: 0,
            h_bra: 0,
            h_brb: 0,
            h_brbr: 0,
            st: 0,
        }
    }
}
impl Device for Cap {
    fn setup(&mut self, s: &mut Setup) {
        // pin a - ESL - ESR - capacitor - pin b
        let after_l = if self.esl > 0.0 {
            let n = s.internal("esl");
            self.coil = Coil::new(self.a, n, 0.0, self.esl);
            self.coil.setup(s, "esl");
            n
        } else {
            self.a
        };
        let top = if self.esr > 0.0 {
            self.mid = s.internal("esr");
            self.resr = G2::new(s, after_l, self.mid);
            self.mid
        } else {
            after_l
        };
        self.top = top;
        if self.ic.is_some() {
            // branch formulation: KCL gets +i at top, -i at b
            self.br = s.branch("");
            self.h_ab = s.entry(top, self.br);
            self.h_bb = s.entry(self.b, self.br);
            self.h_bra = s.entry(self.br, top);
            self.h_brb = s.entry(self.br, self.b);
            self.h_brbr = s.entry(self.br, self.br);
            self.h_ba = 0;
            self.st = s.state_charge();
        } else {
            self.cap = Cap2::new(s, top, self.b);
        }
    }
    fn noise(&self, _x: &[f64], out: &mut Vec<crate::noise::NoiseSrc>) {
        if self.esr > 0.0 {
            out.push(crate::noise::NoiseSrc::thermal("esr", self.resr.a, self.resr.b, 1.0 / self.esr, crate::noise::T_NOM));
        }
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        if self.esl > 0.0 {
            self.coil.load_l(cx, self.esl);
        }
        if self.esr > 0.0 {
            self.resr.conductance(cx, 1.0 / self.esr);
        }
        match self.ic {
            None => self.cap.load(cx, self.c),
            Some(ic) => {
                let top = self.top;
                cx.m[self.h_ab] += 1.0;
                cx.m[self.h_bb] -= 1.0;
                let v = cx.x[top] - cx.x[self.b];
                if cx.dc() {
                    // ngspice: IC= only matters with uic (Engine::uic_start records q = C ic here);
                    // the DC operating point sees an open capacitor: i = 0
                    // (a rebuilt part of a live edit records the charge it really holds)
                    let q = if cx.uic { self.c * ic } else { self.c * v };
                    cx.integrate(self.st, q);
                    cx.m[self.h_brbr] += 1.0;
                } else {
                    // i - (geq v + ieq) = 0
                    let (cq, ag0) = cx.integrate(self.st, self.c * v);
                    let geq = ag0 * self.c;
                    cx.m[self.h_brbr] += 1.0;
                    cx.m[self.h_bra] -= geq;
                    cx.m[self.h_brb] += geq;
                    cx.rhs[self.br] += cq - geq * v;
                }
                let _ = self.h_ba;
            }
        }
    }
    fn pin_currents(&self, x: &[f64], st: &States, out: &mut [f64]) {
        let i = if self.esl > 0.0 {
            self.coil.i(x)
        } else {
            match self.ic {
                None => self.cap.current(st),
                Some(_) => x[self.br],
            }
        };
        out[0] = i;
        out[1] = -i;
    }
    fn update(&mut self, p: &Part) -> Result<bool, Diag> {
        let esr = p.num("esr", 0.0);
        let esl = p.num("esl", 0.0);
        if super::passive_x::cap_wants(p) {
            return Ok(false); // a tempco, leakage or bias curve was added: passive_x::CapX
        }
        if (esr > 0.0) != (self.esr > 0.0) || (esl > 0.0) != (self.esl > 0.0) || p.has("ic") != self.ic.is_some() {
            return Ok(false);
        }
        self.esr = esr;
        self.esl = esl;
        self.c = super::passive_x::cap_value(p);
        if self.ic.is_some() {
            self.ic = Some(p.num("ic", 0.0));
        }
        Ok(true)
    }
    fn keep_on_update(&self, old: &Part, new: &Part, _x: &[f64]) -> Vec<Keep> {
        let st = if self.ic.is_some() { self.st } else { self.cap.st };
        // the trimmer's value follows cmin / cmax / pos (passive_x::cap_value), every other capacitor its `c`
        let (o, n) = (super::passive_x::cap_value(old), super::passive_x::cap_value(new));
        (o > 0.0 && n > 0.0 && o.is_finite() && n.is_finite() && o != n).then(|| Keep::Scale(st, n / o)).into_iter().collect()
    }
}

/// Inductor: branch current unknown, flux state, series dcr, optional ic. `cp` (parallel capacitance, which sets the
/// self-resonance) and `rp` (parallel resistance: core and winding loss at the self-resonance) sit across the whole
/// branch (dcr + L), the usual real-inductor / ferrite-bead model: Z = (dcr + sL) || 1/(s cp) || rp.
pub struct Ind {
    a: usize,
    b: usize,
    l: f64,
    dcr: f64,
    cp: f64,
    rp: f64,
    cpar: Cap2,
    gpar: G2,
    ic: Option<f64>,
    br: usize,
    h: [usize; 5],
    st: usize,
}
impl Ind {
    pub fn new(p: &Part) -> Ind {
        Ind {
            a: p.nets[0],
            b: p.nets[1],
            l: p.num("l", 1e-3),
            dcr: p.num("dcr", 0.0),
            cp: p.num("cp", 0.0),
            rp: p.num("rp", f64::INFINITY),
            cpar: Cap2::default(),
            gpar: G2::default(),
            ic: if p.has("ic") { Some(p.num("ic", 0.0)) } else { None },
            br: 0,
            h: [0; 5],
            st: 0,
        }
    }
}
impl Device for Ind {
    fn setup(&mut self, s: &mut Setup) {
        self.br = s.branch("");
        self.h = [
            s.entry(self.a, self.br),
            s.entry(self.b, self.br),
            s.entry(self.br, self.a),
            s.entry(self.br, self.b),
            s.entry(self.br, self.br),
        ];
        self.st = s.state_flux();
        if self.cp > 0.0 {
            self.cpar = Cap2::new(s, self.a, self.b);
        }
        if self.rp.is_finite() {
            self.gpar = G2::new(s, self.a, self.b);
        }
    }
    fn noise(&self, _x: &[f64], out: &mut Vec<crate::noise::NoiseSrc>) {
        // dcr sits in the branch equation: a series voltage generator 4kT dcr
        if self.dcr > 0.0 {
            out.push(crate::noise::NoiseSrc::thermal_v("dcr", self.br, self.dcr, crate::noise::T_NOM));
        }
        if self.rp.is_finite() && self.rp > 0.0 {
            out.push(crate::noise::NoiseSrc::thermal("rp", self.a, self.b, 1.0 / self.rp, crate::noise::T_NOM));
        }
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        if self.cp > 0.0 {
            self.cpar.load(cx, self.cp);
        }
        if self.rp.is_finite() {
            self.gpar.conductance(cx, 1.0 / self.rp);
        }
        let m = &mut cx.m;
        m[self.h[0]] += 1.0;
        m[self.h[1]] -= 1.0;
        let i = cx.x[self.br];
        if cx.dc() && cx.uic {
            if let Some(ic) = self.ic {
                // ngspice: IC= only matters with uic (flux L ic recorded for Engine::uic_start);
                // the DC operating point sees a short (plus dcr)
                cx.integrate(self.st, self.l * ic);
                cx.m[self.h[2]] += 1.0;
                cx.m[self.h[3]] -= 1.0;
                cx.m[self.h[4]] -= self.dcr;
                return;
            }
        }
        cx.m[self.h[2]] += 1.0;
        cx.m[self.h[3]] -= 1.0;
        let (cq, ag0) = cx.integrate(self.st, self.l * i);
        // va - vb - dcr i - (ag0 L i + (cq - ag0 L i0)) = 0
        cx.m[self.h[4]] -= self.dcr + ag0 * self.l;
        cx.rhs[self.br] += cq - ag0 * self.l * i;
    }
    fn pin_currents(&self, x: &[f64], st: &States, out: &mut [f64]) {
        let mut i = x[self.br];
        if self.cp > 0.0 {
            i += self.cpar.current(st);
        }
        if self.rp.is_finite() {
            i += self.gpar.v(x) / self.rp;
        }
        out[0] = i;
        out[1] = -i;
    }
    fn update(&mut self, p: &Part) -> Result<bool, Diag> {
        let (cp, rp) = (p.num("cp", 0.0), p.num("rp", f64::INFINITY));
        if super::passive_x::ind_wants(p) {
            return Ok(false); // a tempco, saturation curve or SRF was added: passive_x::IndX
        }
        // a parallel branch appearing or disappearing needs new matrix entries
        if (cp > 0.0) != (self.cp > 0.0) || rp.is_finite() != self.rp.is_finite() {
            return Ok(false);
        }
        self.cp = cp;
        self.rp = rp;
        self.l = p.num("l", 1e-3);
        self.dcr = p.num("dcr", 0.0);
        if self.ic.is_some() {
            self.ic = Some(p.num("ic", 0.0));
        }
        Ok(true)
    }
    fn keep_on_update(&self, old: &Part, new: &Part, _x: &[f64]) -> Vec<Keep> {
        let mut v: Vec<Keep> = scale_of(old, new, "l", 1e-3).map(|r| Keep::Scale(self.st, r)).into_iter().collect();
        if self.cp > 0.0 {
            v.extend(scale_of(old, new, "cp", 0.0).map(|r| Keep::Scale(self.cpar.st, r)));
        }
        v
    }
    fn branch(&self) -> Option<usize> {
        Some(self.br)
    }
}

/// Coupled inductors: lp, ls = lp*ratio^2, M = k sqrt(lp ls).
pub struct Xfmr {
    n: [usize; 4],
    l1: f64,
    l2: f64,
    m: f64,
    b1: usize,
    b2: usize,
    h: Vec<usize>,
    s1: usize,
    s2: usize,
}
impl Xfmr {
    pub fn new(p: &Part) -> Xfmr {
        let lp = p.num("lp", 1e-3);
        let ratio = p.num("ratio", 1.0);
        let k = p.num("k", 0.999).clamp(0.0, 0.999999);
        let l2 = lp * ratio * ratio;
        Xfmr { n: [p.nets[0], p.nets[1], p.nets[2], p.nets[3]], l1: lp, l2, m: k * (lp * l2).sqrt(), b1: 0, b2: 0, h: vec![], s1: 0, s2: 0 }
    }
}
impl Device for Xfmr {
    fn setup(&mut self, s: &mut Setup) {
        self.b1 = s.branch("primary");
        self.b2 = s.branch("secondary");
        let [p1, p2, s1, s2] = self.n;
        let (b1, b2) = (self.b1, self.b2);
        self.h = vec![
            s.entry(p1, b1),
            s.entry(p2, b1),
            s.entry(s1, b2),
            s.entry(s2, b2),
            s.entry(b1, p1),
            s.entry(b1, p2),
            s.entry(b2, s1),
            s.entry(b2, s2),
            s.entry(b1, b1),
            s.entry(b1, b2),
            s.entry(b2, b1),
            s.entry(b2, b2),
        ];
        self.s1 = s.state_flux();
        self.s2 = s.state_flux();
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        let h = &self.h;
        let m = &mut cx.m;
        m[h[0]] += 1.0;
        m[h[1]] -= 1.0;
        m[h[2]] += 1.0;
        m[h[3]] -= 1.0;
        m[h[4]] += 1.0;
        m[h[5]] -= 1.0;
        m[h[6]] += 1.0;
        m[h[7]] -= 1.0;
        let (i1, i2) = (cx.x[self.b1], cx.x[self.b2]);
        let f1 = self.l1 * i1 + self.m * i2;
        let f2 = self.m * i1 + self.l2 * i2;
        let (c1, ag0) = cx.integrate(self.s1, f1);
        let (c2, _) = cx.integrate(self.s2, f2);
        // tiny winding resistance keeps DC well posed
        let rw = 1e-6;
        cx.m[h[8]] -= ag0 * self.l1 + rw;
        cx.m[h[9]] -= ag0 * self.m;
        cx.m[h[10]] -= ag0 * self.m;
        cx.m[h[11]] -= ag0 * self.l2 + rw;
        cx.rhs[self.b1] += c1 - ag0 * f1;
        cx.rhs[self.b2] += c2 - ag0 * f2;
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        out[0] = x[self.b1];
        out[1] = -x[self.b1];
        out[2] = x[self.b2];
        out[3] = -x[self.b2];
    }
    fn update(&mut self, p: &Part) -> Result<bool, Diag> {
        *self = Xfmr { b1: self.b1, b2: self.b2, h: std::mem::take(&mut self.h), s1: self.s1, s2: self.s2, ..Xfmr::new(p) };
        Ok(true)
    }
    /// Winding fluxes at the present currents: an edited lp, ratio or k keeps both currents.
    fn charges(&self, x: &[f64]) -> Vec<(usize, f64)> {
        let (i1, i2) = (x[self.b1], x[self.b2]);
        vec![(self.s1, self.l1 * i1 + self.m * i2), (self.s2, self.m * i1 + self.l2 * i2)]
    }
}

pub struct Switch {
    a: usize,
    b: usize,
    closed: bool,
    ron: f64,
    roff: f64,
    g2: G2,
}
impl Switch {
    pub fn new(p: &Part) -> Switch {
        Switch {
            a: p.nets[0],
            b: p.nets[1],
            closed: p.num("closed", 1.0) != 0.0,
            ron: p.num("ron", 0.01),
            roff: p.num("roff", 1e9),
            g2: G2::default(),
        }
    }
    fn g(&self) -> f64 {
        if self.closed {
            1.0 / self.ron
        } else {
            1.0 / self.roff
        }
    }
}
impl Device for Switch {
    fn setup(&mut self, s: &mut Setup) {
        self.g2 = G2::new(s, self.a, self.b);
    }
    fn noise(&self, _x: &[f64], out: &mut Vec<crate::noise::NoiseSrc>) {
        out.push(crate::noise::NoiseSrc::thermal("thermal", self.a, self.b, self.g(), crate::noise::T_NOM));
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        self.g2.conductance(cx, self.g());
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        let i = self.g2.v(x) * self.g();
        out[0] = i;
        out[1] = -i;
    }
    fn update(&mut self, p: &Part) -> Result<bool, Diag> {
        *self = Switch { g2: self.g2, ..Switch::new(p) };
        Ok(true)
    }
    fn ui_state(&self, _x: &[f64]) -> f64 {
        self.closed as u8 as f64
    }
}

/// Voltage-controlled switch, smooth in log(g) between voff and von. With `hold` it is SPICE's switch with hysteresis
/// (VT = (von + voff) / 2, VH = (von - voff) / 2): on above von, off below voff, and between them it keeps its state
/// (`ic` 1: it starts on).
pub struct VSwitch {
    n: [usize; 4],
    von: f64,
    voff: f64,
    lgon: f64,
    lgoff: f64,
    /// Some(on): a switch with hysteresis and its state
    hold: Option<bool>,
    g2: G2,
    gm: Vccs,
}
impl VSwitch {
    pub fn new(p: &Part) -> VSwitch {
        let ron = p.num("ron", 0.01);
        let roff = p.num("roff", 1e9);
        VSwitch {
            n: [p.nets[0], p.nets[1], p.nets[2], p.nets[3]],
            von: p.num("von", 1.0),
            voff: p.num("voff", 0.0),
            lgon: -ron.cr_ln(),
            lgoff: -roff.cr_ln(),
            hold: (p.num("hold", 0.0) != 0.0).then(|| p.num("ic", 0.0) != 0.0),
            g2: G2::default(),
            gm: Vccs::default(),
        }
    }
    /// The state of a switch with hysteresis at the control voltage of `x`.
    fn held(&self, x: &[f64]) -> Option<bool> {
        let on = self.hold?;
        let vc = x[self.n[2]] - x[self.n[3]];
        Some(if vc > self.von { true } else if vc < self.voff { false } else { on })
    }
    /// (g, dg/dvc)
    fn g(&self, vc: f64) -> (f64, f64) {
        if let Some(on) = self.hold {
            return (if on { self.lgon } else { self.lgoff }.cr_exp(), 0.0);
        }
        let span = self.von - self.voff;
        let span = if span.abs() < 1e-9 { 1e-9_f64.copysign(span + 1e-30) } else { span };
        let u = (vc - self.voff) / span;
        let s = smoothstep(u);
        let ds = if (0.0..=1.0).contains(&u) { 6.0 * u * (1.0 - u) / span } else { 0.0 };
        let lg = self.lgoff + s * (self.lgon - self.lgoff);
        let g = lg.cr_exp();
        (g, g * (self.lgon - self.lgoff) * ds)
    }
}
impl Device for VSwitch {
    fn setup(&mut self, s: &mut Setup) {
        self.g2 = G2::new(s, self.n[0], self.n[1]);
        self.gm = Vccs::new(s, self.n[0], self.n[1], self.n[2], self.n[3]);
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        let vab = cx.x[self.n[0]] - cx.x[self.n[1]];
        let vc = cx.x[self.n[2]] - cx.x[self.n[3]];
        let (g, dg) = self.g(vc);
        let i = g * vab;
        let gm = dg * vab;
        self.g2.conductance(cx, g);
        self.gm.stamp(cx, gm);
        self.g2.current(cx, i - g * vab - gm * vc);
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        let vab = x[self.n[0]] - x[self.n[1]];
        let (g, _) = self.g(x[self.n[2]] - x[self.n[3]]);
        out[0] = g * vab;
        out[1] = -g * vab;
        out[2] = 0.0;
        out[3] = 0.0;
    }
    fn update(&mut self, p: &Part) -> Result<bool, Diag> {
        let was = self.hold;
        *self = VSwitch { g2: self.g2, gm: self.gm, ..VSwitch::new(p) };
        if self.hold.is_some() && was.is_some() {
            self.hold = was;
        }
        Ok(true)
    }
    fn event(&self, a: &AcceptCtx) -> bool {
        self.held(a.x) != self.hold
    }
    fn accept(&mut self, a: &AcceptCtx) -> bool {
        let now = self.held(a.x);
        std::mem::replace(&mut self.hold, now) != now
    }
    fn save(&self) -> Vec<f64> {
        self.hold.map(|on| on as u8 as f64).into_iter().collect()
    }
    fn restore(&mut self, s: &[f64]) {
        if let (Some(on), Some(v)) = (&mut self.hold, s.first()) {
            *on = *v != 0.0;
        }
    }
}

/// Fuse: resistor that opens permanently when |i| exceeds itrip.
pub struct Fuse {
    a: usize,
    b: usize,
    id: String,
    r: f64,
    itrip: f64,
    blown: bool,
    g2: G2,
    diags: Vec<Diag>,
}
impl Fuse {
    pub fn new(p: &Part) -> Fuse {
        Fuse { a: p.nets[0], b: p.nets[1], id: p.id.clone(), r: p.num("r", 0.01), itrip: p.num("itrip", 1.0), blown: false, g2: G2::default(), diags: vec![] }
    }
    fn g(&self) -> f64 {
        if self.blown {
            1e-9
        } else {
            1.0 / self.r
        }
    }
}
impl Device for Fuse {
    fn setup(&mut self, s: &mut Setup) {
        self.g2 = G2::new(s, self.a, self.b);
    }
    fn noise(&self, _x: &[f64], out: &mut Vec<crate::noise::NoiseSrc>) {
        out.push(crate::noise::NoiseSrc::thermal("thermal", self.a, self.b, self.g(), crate::noise::T_NOM));
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        self.g2.conductance(cx, self.g());
    }
    fn event(&self, a: &AcceptCtx) -> bool {
        !self.blown && !a.dc && (self.g2.v(a.x) * self.g()).abs() > self.itrip
    }
    fn accept(&mut self, a: &AcceptCtx) -> bool {
        if !self.blown && !a.dc && (self.g2.v(a.x) * self.g()).abs() > self.itrip {
            self.blown = true;
            self.diags.push(
                Diag::warning(
                    codes::E_PARAM,
                    format!("{} blew at t = {}: current exceeded itrip = {}.", self.id, crate::diag::eng(a.t, "s"), crate::diag::eng(self.itrip, "A")),
                    format!("Raise {} itrip or reduce the load. Edit the circuit to reset it.", self.id),
                )
                .with_parts([self.id.clone()])
                .at_time(a.t),
            );
            return true;
        }
        false
    }
    fn take_diags(&mut self) -> Vec<Diag> {
        std::mem::take(&mut self.diags)
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        let i = self.g2.v(x) * self.g();
        out[0] = i;
        out[1] = -i;
    }
    fn ui_state(&self, _x: &[f64]) -> f64 {
        self.blown as u8 as f64
    }
    fn save(&self) -> Vec<f64> {
        vec![self.blown as u8 as f64]
    }
    fn restore(&mut self, s: &[f64]) {
        self.blown = s.first().copied().unwrap_or(0.0) != 0.0;
    }
    fn update(&mut self, p: &Part) -> Result<bool, Diag> {
        self.r = p.num("r", 0.01);
        self.itrip = p.num("itrip", 1.0);
        Ok(true)
    }
}
