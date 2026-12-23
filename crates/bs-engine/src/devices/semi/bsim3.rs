//! BSIM3v3.2 and 3.1 MOSFET (`level` 7, 8 or 49 of an `nmos` / `pmos`), the equations of the BSIM3v3.2.2 manual, University of California, Berkeley, as ngspice runs
//! them (`VERSION=3.1` has its own code there: [`is_v31`]): threshold with short, narrow and DIBL terms, `mobmod` 1 to 3, Rds inside the current, channel length modulation, substrate
//! current, charges of `capmod` 2 and 3 with the 40/60, 50/50 and 0/100 split, overlap and junction charges, sheet resistances, length and width binning.
//!
//! The drain current and the four terminal charges are written once in dual numbers (value and slopes over Vgs, Vds, Vbs), so a conductance is always the
//! slope of the current that is stamped. Not here: NQS, `capmod` 0 and 1 ([`Bsim3Model::refused`] names them; the converter keeps such a card in ngspice).

use super::{Pr, CTOK, REFTEMP};
use crate::circuit::Part;
use crate::device::Device;
use crate::diag::Diag;
use crate::engine::{AcceptCtx, LoadCtx, Setup, States};
use crate::math::CrMath as _;
use crate::num::{fetlim, limvds, pnjlim};
use std::ops::{Add, Div, Mul, Neg, Sub};

const EPSOX: f64 = 3.453133e-11;
const EPSSI: f64 = 1.03594e-10;
const KBOQ: f64 = 8.617087e-5;
const Q: f64 = 1.60219e-19;
const MAX_EXP: f64 = 5.834617425e14;
const MIN_EXP: f64 = 1.713908431e-15;
const EXP_T: f64 = 34.0;

/// A value with its slopes over Vgs, Vds and Vbs.
#[derive(Clone, Copy, Debug, Default)]
struct D {
    v: f64,
    d: [f64; 3],
}

fn c(v: f64) -> D {
    D { v, d: [0.0; 3] }
}

impl D {
    fn var(v: f64, k: usize) -> D {
        let mut d = [0.0; 3];
        d[k] = 1.0;
        D { v, d }
    }
    fn map(self, v: f64, s: f64) -> D {
        D { v, d: [self.d[0] * s, self.d[1] * s, self.d[2] * s] }
    }
    fn sqrt(self) -> D {
        let r = self.v.max(0.0).sqrt();
        self.map(r, if r > 0.0 { 0.5 / r } else { 0.0 })
    }
    fn cr_exp(self) -> D {
        let e = self.v.cr_exp();
        self.map(e, e)
    }
    fn cr_ln(self) -> D {
        self.map(self.v.cr_ln(), 1.0 / self.v)
    }
    fn sq(self) -> D {
        self * self
    }
}
impl Add for D {
    type Output = D;
    fn add(self, o: D) -> D {
        D { v: self.v + o.v, d: [self.d[0] + o.d[0], self.d[1] + o.d[1], self.d[2] + o.d[2]] }
    }
}
impl Sub for D {
    type Output = D;
    fn sub(self, o: D) -> D {
        D { v: self.v - o.v, d: [self.d[0] - o.d[0], self.d[1] - o.d[1], self.d[2] - o.d[2]] }
    }
}
impl Mul for D {
    type Output = D;
    fn mul(self, o: D) -> D {
        let f = |k: usize| self.d[k] * o.v + self.v * o.d[k];
        D { v: self.v * o.v, d: [f(0), f(1), f(2)] }
    }
}
impl Div for D {
    type Output = D;
    fn div(self, o: D) -> D {
        let q = self.v / o.v;
        let f = |k: usize| (self.d[k] - q * o.d[k]) / o.v;
        D { v: q, d: [f(0), f(1), f(2)] }
    }
}
impl Neg for D {
    type Output = D;
    fn neg(self) -> D {
        self.map(-self.v, -1.0)
    }
}
macro_rules! with_f64 {
    ($($t:ident $f:ident),*) => {$(
        impl $t<f64> for D {
            type Output = D;
            fn $f(self, o: f64) -> D {
                $t::$f(self, c(o))
            }
        }
        impl $t<D> for f64 {
            type Output = D;
            fn $f(self, o: D) -> D {
                $t::$f(c(self), o)
            }
        }
    )*};
}
with_f64!(Add add, Sub sub, Mul mul, Div div);

/// Card parameters that also come as `l..`, `w..` and `p..` (their slopes over 1 / Leff, 1 / Weff and the product).
const BINNED: &[&str] = &[
    "tox", "toxm", "cdsc", "cdscb", "cdscd", "cit", "nfactor", "xj", "vsat", "at", "a0", "ags", "a1", "a2", "keta", "nsub", "nch", "npeak", "ngate", "gamma1", "gamma2",
    "vbx", "vbm", "xt", "k1", "kt1", "kt1l", "kt2", "k2", "k3", "k3b", "w0", "nlx", "dvt0", "dvt1", "dvt2", "dvt0w", "dvt1w", "dvt2w", "drout", "dsub", "vth0", "vtho",
    "ua", "ua1", "ub", "ub1", "uc", "uc1", "u0", "ute", "voff", "delta", "rdsw", "prwg", "prwb", "prt", "eta0", "etab", "pclm", "pdiblc1", "pdiblc2", "pdiblcb",
    "pscbe1", "pscbe2", "pvag", "wr", "dwg", "dwb", "b0", "b1", "alpha0", "alpha1", "beta0", "vfb", "cgsl", "cgdl", "ckappa", "cf", "clc", "cle", "vfbcv", "acde",
    "moin", "noff", "voffcv",
];

/// The other parameters of the card and the instance.
const PLAIN: &[&str] = &[
    "level", "version", "mobmod", "capmod", "binunit", "paramchk", "noimod", "nqsmod", "xl", "xw", "tnom", "cgso", "cgdo", "cgbo", "xpart", "elm", "rsh", "js", "jsw",
    "pb", "mj", "pbsw", "mjsw", "cj", "cjsw", "nj", "pbswg", "mjswg", "cjswg", "xti", "lint", "ll", "llc", "lln", "lw", "lwc", "lwn", "lwl", "lwlc", "wint", "wl", "wlc",
    "wln", "ww", "wwc", "wwn", "wwl", "wwlc", "dwc", "dlc", "tpb", "tcj", "tpbsw", "tcjsw", "tpbswg", "tcjswg", "ijth", "lmin", "lmax", "wmin", "wmax", "em", "ef", "af",
    "kf", "noia", "noib", "noic", "l", "w", "ad", "as", "pd", "ps", "nrd", "nrs", "temp", "dtemp", "mult", "acm", "calcacm",
];

/// The parameters of the element card.
const INSTANCE: &[&str] = &["l", "w", "ad", "as", "pd", "ps", "nrd", "nrs", "temp", "dtemp", "mult"];

/// `k` (lower case) is a parameter of this model.
/// The parameters ngspice's BSIM3v3.1 (`VERSION=3.1`) does not read.
const SINCE_32: &[&str] = &[
    "toxm", "npeak", "alpha1", "vfb", "acde", "moin", "noff", "voffcv", "xl", "xw", "llc", "lwc", "lwlc", "wlc",
    "wwc", "wwlc", "tpb", "tcj", "tpbsw", "tcjsw", "tpbswg", "tcjswg", "ijth",
];

/// A card of BSIM3v3.1: its charges use a flat-band voltage that follows the threshold, its junctions go straight from 0.5 V on, and it does not know
/// the parameters of [`SINCE_32`]. ngspice runs its own 3.1 code for it.
fn is_v31(version: Option<f64>) -> bool {
    version.is_some_and(|v| (3.1 - 1e-9..3.2 - 1e-9).contains(&v))
}

pub fn known(k: &str) -> bool {
    PLAIN.contains(&k) || BINNED.contains(&k) || (matches!(k.as_bytes().first(), Some(b'l' | b'w' | b'p')) && BINNED.contains(&&k[1..]))
}

/// The part's `level` names a BSIM3v3 card.
pub fn is_bsim3(p: &Part) -> bool {
    matches!(p.num("level", 1.0) as i64, 7 | 8 | 49)
}

/// Model card and instance.
#[derive(Clone, Debug)]
pub struct Bsim3Model {
    pub pmos: bool,
    kv: Vec<(String, f64)>,
    mult: f64,
    temp: Option<f64>,
    dtemp: f64,
}

/// The size and temperature dependent values.
#[derive(Clone, Debug, Default)]
struct Sz {
    leff: f64,
    weff: f64,
    lcv: f64,
    wcv: f64,
    cox: f64,
    tox: f64,
    vtm: f64,
    tr: f64,
    phi: f64,
    sqrt_phi: f64,
    phis3: f64,
    xdep0: f64,
    vbi: f64,
    cdep0: f64,
    ldeb: f64,
    litl: f64,
    factor1: f64,
    vbsc: f64,
    vfb: f64,
    vfbzb: f64,
    vth0: f64,
    k1: f64,
    k1ox: f64,
    k2ox: f64,
    theta0vb0: f64,
    theta_rout: f64,
    acv: f64,
    u0t: f64,
    vsatt: f64,
    rds0: f64,
    ua: f64,
    ub: f64,
    uc: f64,
    cgso: f64,
    cgdo: f64,
    cgbo: f64,
    // binned card values used in the bias equations
    dvt0: f64,
    dvt1: f64,
    dvt2: f64,
    dvt0w: f64,
    dvt1w: f64,
    dvt2w: f64,
    nlx: f64,
    w0: f64,
    k3: f64,
    k3b: f64,
    kt1: f64,
    kt1l: f64,
    kt2: f64,
    eta0: f64,
    etab: f64,
    nfactor: f64,
    cdsc: f64,
    cdscb: f64,
    cdscd: f64,
    cit: f64,
    ngate: f64,
    voff: f64,
    dwg: f64,
    dwb: f64,
    prwg: f64,
    prwb: f64,
    a0: f64,
    ags: f64,
    a1: f64,
    a2: f64,
    b0: f64,
    b1: f64,
    keta: f64,
    delta: f64,
    pclm: f64,
    pdiblcb: f64,
    pvag: f64,
    pscbe1: f64,
    pscbe2: f64,
    alpha0: f64,
    alpha1: f64,
    beta0: f64,
    noff: f64,
    voffcv: f64,
    acde: f64,
    moin: f64,
    cgsl: f64,
    cgdl: f64,
    ckappa: f64,
    xj: f64,
    mobmod: i32,
    capmod: i32,
    v31: bool,
    xpart: f64,
    /// source and drain junction: saturation current, bottom, side and gate side capacitance
    js: [f64; 2],
    cjb: [[f64; 3]; 2],
    pb: [f64; 3],
    mj: [f64; 3],
    nvtm: f64,
    vjm: [f64; 2],
    rd: f64,
    rs: f64,
}

/// The bias results of the forward device.
#[derive(Clone, Copy, Debug, Default)]
struct Out {
    ids: D,
    isub: D,
    qg: D,
    qb: D,
    qd: D,
    vth: f64,
}

/// `x` for x at or above -0.5, and the manual's smooth continuation below (`(1 + 3x) / (3 + 8x)`).
fn above(x: D) -> D {
    if x.v >= -0.5 {
        1.0 + x
    } else {
        (1.0 + 3.0 * x) / (3.0 + 8.0 * x)
    }
}

/// `1 / (1 + x)` for x at or above -0.9, and its continuation below.
fn inv_above(x: D) -> D {
    if x.v >= -0.9 {
        1.0 / (1.0 + x)
    } else {
        (17.0 + 20.0 * x) / (0.8 + x)
    }
}

impl Bsim3Model {
    pub fn from_part(p: &Part) -> Bsim3Model {
        let r = Pr::new(p);
        Bsim3Model { pmos: p.kind == "pmos", mult: r.or(&["mult"], 1.0), temp: r.get(&["temp"]).map(|t| t + CTOK), dtemp: r.or(&["dtemp"], 0.0), kv: r.kv }
    }
    /// What of a card this device does not have, in words; None when it runs.
    pub fn refused(get: impl Fn(&str) -> Option<f64>) -> Option<String> {
        if let Some(v) = get("version").filter(|v| (3.0..3.1 - 1e-9).contains(v)) {
            return Some(format!("VERSION={v}"));
        }
        let v31 = is_v31(get("version"));
        let cap = get("capmod").unwrap_or(if v31 { 2.0 } else { 3.0 });
        if v31 && cap == 3.0 {
            return Some("VERSION=3.1 and CAPMOD=3".into());
        }
        if cap != 2.0 && cap != 3.0 {
            return Some(format!("CAPMOD={cap}"));
        }
        if !(1.0..=3.0).contains(&get("mobmod").unwrap_or(1.0)) {
            return Some("MOBMOD outside 1 to 3".into());
        }
        if get("acm").unwrap_or(0.0) != 0.0 {
            return Some("ACM".into());
        }
        if get("nqsmod").unwrap_or(0.0) != 0.0 {
            return Some("NQSMOD=1".into());
        }
        None
    }
    /// The parameters of its ngspice card. LEVEL=49: 8 is BSIM4 in ngspice's PSpice mode, the mode vendor models run in.
    pub fn spice_params(&self) -> String {
        let mut s = String::from("LEVEL=49");
        if self.get("version").is_none() {
            s.push_str(" VERSION=3.2");
        }
        for (k, v) in self.kv.iter().filter(|(k, _)| known(k) && k != "level" && !INSTANCE.contains(&k.as_str())) {
            s.push_str(&format!(" {}={}", k.to_ascii_uppercase(), crate::export::num(*v)));
        }
        s
    }
    /// What stands on its element card.
    pub fn spice_instance(&self) -> String {
        let f = crate::export::num;
        let mut s = String::new();
        for (k, v) in self.kv.iter().filter(|(k, _)| matches!(k.as_str(), "l" | "w" | "ad" | "as" | "pd" | "ps" | "nrd" | "nrs")) {
            s.push_str(&format!(" {}={}", k.to_ascii_uppercase(), f(*v)));
        }
        if self.mult != 1.0 {
            s.push_str(&format!(" M={}", f(self.mult)));
        }
        if let Some(t) = self.temp {
            s.push_str(&format!(" TEMP={}", f(t + self.dtemp - CTOK)));
        } else if self.dtemp != 0.0 {
            s.push_str(&format!(" DTEMP={}", f(self.dtemp)));
        }
        s
    }
    fn get(&self, k: &str) -> Option<f64> {
        if SINCE_32.contains(&k) && is_v31(self.version()) {
            return None;
        }
        self.kv.iter().find(|(n, _)| n == k).map(|(_, v)| *v)
    }
    fn version(&self) -> Option<f64> {
        self.kv.iter().find(|(n, _)| n == "version").map(|(_, v)| *v)
    }
    fn or(&self, k: &str, d: f64) -> f64 {
        self.get(k).unwrap_or(d)
    }

    fn size(&self) -> Sz {
        let o = |k: &str, d: f64| self.or(k, d);
        let ty = if self.pmos { -1.0 } else { 1.0 };
        let tnom = self.get("tnom").map(|t| t + CTOK).unwrap_or(REFTEMP);
        let temp = self.temp.unwrap_or(REFTEMP) + self.dtemp;
        let tox = o("tox", 150e-10);
        let toxm = o("toxm", tox);
        let cox = EPSOX / tox;
        let (l, w) = (o("l", 5e-6) + o("xl", 0.0), o("w", 5e-6) + o("xw", 0.0));
        let (lint, wint) = (o("lint", 0.0), o("wint", 0.0));
        let grow = |a: &str, b: &str, cc: &str, na: &str, nb: &str| {
            let (t0, t1) = (l.cr_powf(o(na, 1.0)), w.cr_powf(o(nb, 1.0)));
            o(a, 0.0) / t0 + o(b, 0.0) / t1 + o(cc, 0.0) / (t0 * t1)
        };
        let dl = lint + grow("ll", "lw", "lwl", "lln", "lwn");
        let dw = wint + grow("wl", "ww", "wwl", "wln", "wwn");
        let gc = |k: &str, d: &str| self.get(k).or_else(|| self.get(d)).unwrap_or(0.0);
        let growc = |a: (&str, &str), b: (&str, &str), cc: (&str, &str), na: &str, nb: &str| {
            let (t0, t1) = (l.cr_powf(o(na, 1.0)), w.cr_powf(o(nb, 1.0)));
            gc(a.0, a.1) / t0 + gc(b.0, b.1) / t1 + gc(cc.0, cc.1) / (t0 * t1)
        };
        let dlc = o("dlc", lint) + growc(("llc", "ll"), ("lwc", "lw"), ("lwlc", "lwl"), "lln", "lwn");
        let dwc = o("dwc", wint) + growc(("wlc", "wl"), ("wwc", "ww"), ("wwlc", "wwl"), "wln", "wwn");
        let (leff, weff, lcv, wcv) = (l - 2.0 * dl, w - 2.0 * dw, l - 2.0 * dlc, w - 2.0 * dwc);
        // binning: X + LX / Leff + WX / Weff + PX / (Leff Weff), in micrometres with BINUNIT 1
        let u = if o("binunit", 1.0) == 1.0 { 1e-6 } else { 1.0 };
        let (il, iw) = (u / leff, u / weff);
        let b = |k: &str, d: f64| o(k, d) + o(&format!("l{k}"), 0.0) * il + o(&format!("w{k}"), 0.0) * iw + o(&format!("p{k}"), 0.0) * il * iw;
        let mobmod = o("mobmod", 1.0) as i32;
        let vtm0 = KBOQ * tnom;
        let vtm = KBOQ * temp;
        let eg = |t: f64| 1.16 - 7.02e-4 * t * t / (t + 1108.0);
        let ni = 1.45e10 * (tnom / 300.15) * (tnom / 300.15).sqrt() * (21.5565981 - eg(tnom) / (2.0 * vtm0)).cr_exp();
        let cm3 = |v: f64, lim: f64| if v > lim { v * 1e-6 } else { v };
        let given_nch = self.get("nch").or_else(|| self.get("npeak"));
        let tr = temp / tnom;
        let dt = tr - 1.0;
        let mut npeak = given_nch.map(|_| b(if self.get("nch").is_some() { "nch" } else { "npeak" }, 1.7e17)).unwrap_or(1.7e17);
        npeak = cm3(npeak, 1e20);
        if given_nch.is_none() {
            if let Some(g1) = self.get("gamma1") {
                let t = g1 * cox;
                npeak = 3.021e22 * t * t;
            }
        }
        let phi = 2.0 * vtm0 * (npeak / ni).cr_ln();
        let sqrt_phi = phi.sqrt();
        let xdep0 = (2.0 * EPSSI / (Q * npeak * 1e6)).sqrt() * sqrt_phi;
        let vbm = -b("vbm", -3.0).abs();
        let (k1, k2);
        if self.get("k1").is_some() || self.get("k2").is_some() {
            k1 = b("k1", 0.53);
            k2 = b("k2", -0.0186);
        } else {
            let nsub = cm3(b("nsub", 6e16), 1e20);
            let vbx = -self.get("vbx").unwrap_or(phi - 7.7348e-4 * npeak * o("xt", 1.55e-7) * o("xt", 1.55e-7)).abs();
            let g1 = self.get("gamma1").unwrap_or(5.753e-12 * npeak.sqrt() / cox);
            let g2 = self.get("gamma2").unwrap_or(5.753e-12 * nsub.sqrt() / cox);
            let t1 = (phi - vbx).sqrt() - sqrt_phi;
            let t2 = (phi * (phi - vbm)).sqrt() - phi;
            k2 = (g1 - g2) * t1 / (2.0 * t2 + vbm);
            k1 = g2 - 2.0 * k2 * (phi - vbm).sqrt();
        }
        let mut vbsc = -30.0;
        if k2 < 0.0 {
            let t0 = 0.5 * k1 / k2;
            vbsc = (0.9 * (phi - t0 * t0)).clamp(-30.0, -3.0);
        }
        vbsc = vbsc.min(vbm);
        let vth0_given = self.get("vth0").or_else(|| self.get("vtho")).is_some();
        let vth_key = if self.get("vth0").is_some() { "vth0" } else { "vtho" };
        let vfb = self.get("vfb").unwrap_or(if vth0_given { ty * b(vth_key, 0.0) - phi - k1 * sqrt_phi } else { -1.0 });
        // the threshold at the sign of the type
        let vth0 = if vth0_given { ty * b(vth_key, 0.0) } else { vfb + phi + k1 * sqrt_phi };
        let (k1ox, k2ox) = (k1 * tox / toxm, k2 * tox / toxm);
        let two = |a: f64| {
            let e = if a > -EXP_T { a.cr_exp() } else { MIN_EXP };
            e * (1.0 + 2.0 * e)
        };
        let factor1 = (EPSSI / EPSOX * tox).sqrt();
        let lt0 = factor1 * xdep0.sqrt();
        let drout = b("drout", 0.56);
        let dsub = self.get("dsub").map(|_| b("dsub", 0.0)).unwrap_or(drout);
        let theta0vb0 = two(-0.5 * dsub * leff / lt0);
        let theta_rout = b("pdiblc1", 0.39) * two(-0.5 * drout * leff / lt0) + b("pdiblc2", 0.0086);
        let vbi = vtm0 * (1e20 * npeak / (ni * ni)).cr_ln();
        let (dvt0, dvt1, dvt0w, dvt1w) = (b("dvt0", 2.2), b("dvt1", 0.53), b("dvt0w", 0.0), b("dvt1w", 5.3e6));
        let (nlx, w0, k3) = (b("nlx", 1.74e-7), b("w0", 2.5e-6), b("k3", 80.0));
        let (kt1, kt1l) = (b("kt1", -0.11), b("kt1l", 0.0));
        let t2 = dvt0w * two(-0.5 * dvt1w * weff * leff / lt0) * (vbi - phi);
        let t3 = dvt0 * two(-0.5 * dvt1 * leff / lt0) * (vbi - phi);
        let t5 = k1ox * ((1.0 + nlx / leff).sqrt() - 1.0) * sqrt_phi + (kt1 + kt1l / leff) * dt;
        let vfbzb = vth0 - t2 - t3 + k3 * tox * phi / (weff + w0) + t5 - phi - k1 * sqrt_phi;
        let mut u0 = b("u0", if self.pmos { 0.025 } else { 0.067 });
        if u0 > 1.0 {
            u0 /= 1e4;
        }
        let uc_d = if mobmod == 3 { (-0.0465, -0.056) } else { (-0.0465e-9, -0.056e-9) };
        // overlaps
        let xj = b("xj", 0.15e-6);
        let ov = |k: &str, kl: &str| self.get(k).unwrap_or(if self.get("dlc").is_some_and(|d| d > 0.0) { (o("dlc", 0.0) * cox - o(kl, 0.0)).max(0.0) } else { 0.6 * xj * cox });
        let cf = self.get("cf").map(|_| b("cf", 0.0)).unwrap_or(2.0 * EPSOX / std::f64::consts::PI * (1.0 + 0.4e-6 / tox).cr_ln());
        // junctions
        let nj = o("nj", 1.0);
        let t = (eg(tnom) / vtm0 - eg(temp) / vtm + o("xti", 3.0) * (temp / tnom).cr_ln()) / nj;
        let (js, jsw) = (o("js", 1e-4) * t.cr_exp(), o("jsw", 0.0) * t.cr_exp());
        let nvtm = vtm * nj;
        let dtn = temp - tnom;
        let (cjsw, pbsw, mjsw) = (o("cjsw", 5e-10), o("pbsw", 1.0), o("mjsw", 0.33));
        let cap = [o("cj", 5e-4) * (1.0 + o("tcj", 0.0) * dtn), cjsw * (1.0 + o("tcjsw", 0.0) * dtn), o("cjswg", cjsw) * (1.0 + o("tcjswg", 0.0) * dtn)];
        let mut jsat = [0.0; 2];
        let mut cjb = [[0.0; 3]; 2];
        let v31 = is_v31(self.version());
        let mut vjm = [0.0; 2];
        for (k, (a, p)) in [("as", "ps"), ("ad", "pd")].iter().enumerate() {
            let (a, p) = (o(a, 0.0), o(p, 0.0));
            jsat[k] = if a <= 0.0 && p <= 0.0 { 1e-14 } else { a * js + p * jsw };
            cjb[k] = if p < weff { [cap[0] * a, 0.0, cap[2] * p] } else { [cap[0] * a, cap[1] * (p - weff), cap[2] * weff] };
            vjm[k] = if v31 {
                0.5
            } else if o("ijth", 0.1) > 0.0 && jsat[k] > 0.0 { nvtm * (o("ijth", 0.1) / jsat[k] + 1.0).cr_ln() } else { f64::INFINITY };
        }
        let rsh = o("rsh", 0.0);
        Sz {
            leff,
            weff,
            lcv,
            wcv,
            cox,
            tox,
            vtm,
            tr,
            phi,
            sqrt_phi,
            phis3: sqrt_phi * phi,
            xdep0,
            vbi,
            cdep0: (Q * EPSSI * npeak * 1e6 / 2.0 / phi).sqrt(),
            ldeb: (EPSSI * vtm0 / (Q * npeak * 1e6)).sqrt() / 3.0,
            litl: (3.0 * xj * tox).sqrt(),
            factor1,
            vbsc,
            vfb,
            vfbzb,
            vth0,
            k1,
            k1ox,
            k2ox,
            theta0vb0,
            theta_rout,
            acv: 1.0 + (b("clc", 0.1e-6) / lcv).cr_powf(b("cle", 0.6)),
            u0t: u0 * tr.cr_powf(b("ute", -1.5)),
            vsatt: b("vsat", 8e4) - b("at", 3.3e4) * dt,
            rds0: (b("rdsw", 0.0) + b("prt", 0.0) * dt) / (weff * 1e6).cr_powf(b("wr", 1.0)),
            ua: b("ua", 2.25e-9) + b("ua1", 4.31e-9) * dt,
            ub: b("ub", 5.87e-19) + b("ub1", -7.61e-18) * dt,
            uc: b("uc", uc_d.0) + b("uc1", uc_d.1) * dt,
            cgso: (ov("cgso", "cgsl") + cf) * wcv,
            cgdo: (ov("cgdo", "cgdl") + cf) * wcv,
            cgbo: self.get("cgbo").unwrap_or(2.0 * o("dwc", wint) * cox) * lcv,
            dvt0,
            dvt1,
            dvt2: b("dvt2", -0.032),
            dvt0w,
            dvt1w,
            dvt2w: b("dvt2w", -0.032),
            nlx,
            w0,
            k3,
            k3b: b("k3b", 0.0),
            kt1,
            kt1l,
            kt2: b("kt2", 0.022),
            eta0: b("eta0", 0.08),
            etab: b("etab", -0.07),
            nfactor: b("nfactor", 1.0),
            cdsc: b("cdsc", 2.4e-4),
            cdscb: b("cdscb", 0.0),
            cdscd: b("cdscd", 0.0),
            cit: b("cit", 0.0),
            ngate: cm3(b("ngate", 0.0), 1e23),
            voff: b("voff", -0.08),
            dwg: b("dwg", 0.0),
            dwb: b("dwb", 0.0),
            prwg: b("prwg", 0.0),
            prwb: b("prwb", 0.0),
            a0: b("a0", 1.0),
            ags: b("ags", 0.0),
            a1: b("a1", 0.0),
            a2: b("a2", 1.0),
            b0: b("b0", 0.0),
            b1: b("b1", 0.0),
            keta: b("keta", -0.047),
            delta: b("delta", 0.01),
            pclm: b("pclm", 1.3),
            pdiblcb: b("pdiblcb", 0.0),
            pvag: b("pvag", 0.0),
            pscbe1: b("pscbe1", 4.24e8),
            pscbe2: b("pscbe2", 1e-5),
            alpha0: b("alpha0", 0.0),
            alpha1: b("alpha1", 0.0),
            beta0: b("beta0", 30.0),
            noff: b("noff", 1.0),
            voffcv: b("voffcv", 0.0),
            acde: b("acde", 1.0) * (npeak / 2e16).cr_powf(-0.25),
            moin: b("moin", 15.0),
            cgsl: b("cgsl", 0.0) * wcv,
            cgdl: b("cgdl", 0.0) * wcv,
            ckappa: b("ckappa", 0.6),
            xj,
            mobmod,
            capmod: o("capmod", if v31 { 2.0 } else { 3.0 }) as i32,
            v31,
            xpart: o("xpart", 0.0),
            js: jsat,
            cjb,
            pb: [o("pb", 1.0) - o("tpb", 0.0) * dtn, pbsw - o("tpbsw", 0.0) * dtn, o("pbswg", pbsw) - o("tpbswg", 0.0) * dtn].map(|x| x.max(0.01)),
            mj: [o("mj", 0.5), mjsw, o("mjswg", mjsw)],
            nvtm,
            vjm,
            rd: rsh * o("nrd", 1.0),
            rs: rsh * o("nrs", 1.0),
        }
    }
}

impl Sz {
    /// Current and charges of the forward device (Vds at or above 0), in the sign of an NMOS.
    fn eval(&self, vgs: f64, vds: f64, vbs: f64) -> Out {
        let s = self;
        let (vgs, vds, vbs) = (D::var(vgs, 0), D::var(vds, 1), D::var(vbs, 2));
        // effective substrate voltage
        let t0 = vbs - s.vbsc - 0.001;
        let mut vbse = s.vbsc + 0.5 * (t0 + (t0.sq() - 0.004 * s.vbsc).sqrt());
        if vbse.v < vbs.v {
            vbse = vbs;
        }
        let (phis, sqrt_phis) = if vbse.v > 0.0 {
            (s.phi * s.phi / (s.phi + vbse), s.phis3 / (s.phi + 0.5 * vbse))
        } else {
            let p = s.phi - vbse;
            (p, p.sqrt())
        };
        let xdep = s.xdep0 * sqrt_phis / s.sqrt_phi;
        let leff = s.leff;
        // threshold
        let t3 = xdep.sqrt();
        let v0 = s.vbi - s.phi;
        let lt1 = s.factor1 * t3 * above(s.dvt2 * vbse);
        let ltw = s.factor1 * t3 * above(s.dvt2w * vbse);
        let two = |a: D| {
            let e = if a.v > -EXP_T { a.cr_exp() } else { c(MIN_EXP) };
            e * (1.0 + 2.0 * e)
        };
        let theta0 = two(-0.5 * s.dvt1 * leff / lt1);
        let delt = s.dvt0 * theta0 * v0;
        let t2 = s.dvt0w * two(-0.5 * s.dvt1w * s.weff * leff / ltw) * v0;
        let t1 = s.k1ox * ((1.0 + s.nlx / leff).sqrt() - 1.0) * s.sqrt_phi + (s.kt1 + s.kt1l / leff + s.kt2 * vbse) * (s.tr - 1.0);
        let mut t3 = s.eta0 + s.etab * vbse;
        if t3.v < 1e-4 {
            t3 = (2e-4 - t3) / (3.0 - 2e4 * t3);
        }
        let dibl = t3 * s.theta0vb0 * vds;
        let vth = s.vth0 - s.k1 * s.sqrt_phi + s.k1ox * sqrt_phis - s.k2ox * vbse - delt - t2 + (s.k3 + s.k3b * vbse) * (s.tox * s.phi / (s.weff + s.w0)) + t1 - dibl;
        // subthreshold swing
        let n = above((s.nfactor * EPSSI / xdep + (s.cdsc + s.cdscb * vbse + s.cdscd * vds) * theta0 + s.cit) / s.cox);
        // poly depletion
        let mut vgse = vgs;
        let t0 = s.vfb + s.phi;
        if s.ngate > 1e18 && s.ngate < 1e25 && vgs.v > t0 {
            let t1 = 1e6 * Q * EPSSI * s.ngate / (s.cox * s.cox);
            let t2 = t1 * ((1.0 + 2.0 * (vgs - t0) / t1).sqrt() - 1.0);
            let t7 = 1.12 - 0.5 * t2.sq() / t1 - 0.05;
            vgse = vgs - (1.12 - 0.5 * (t7 + (t7.sq() + 0.224).sqrt()));
        }
        let vgst = vgse - vth;
        // effective gate drive
        let t10 = 2.0 * n * s.vtm;
        let nvt = vgst / t10;
        let ea = (2.0 * s.voff - vgst) / t10;
        let vgste = if nvt.v > EXP_T {
            vgst
        } else if ea.v > EXP_T {
            s.vtm * s.cdep0 / s.cox * ((vgst - s.voff) / (n * s.vtm)).cr_exp()
        } else {
            t10 * (1.0 + nvt.cr_exp()).cr_ln() / (1.0 + t10 * (s.cox / (s.vtm * s.cdep0)) * ea.cr_exp())
        };
        // width and Rds
        let mut weff = s.weff - 2.0 * (s.dwg * vgste + s.dwb * (sqrt_phis - s.sqrt_phi));
        if weff.v < 2e-8 {
            weff = 2e-8 * (4e-8 - weff) / (6e-8 - 2.0 * weff);
        }
        let t0 = s.prwg * vgste + s.prwb * (sqrt_phis - s.sqrt_phi);
        let rds = if t0.v >= -0.9 { s.rds0 * (1.0 + t0) } else { s.rds0 * (0.8 + t0) / (17.0 + 20.0 * t0) };
        // bulk charge
        let t1 = 0.5 * s.k1ox / sqrt_phis;
        let t5 = leff / (leff + 2.0 * (s.xj * xdep).sqrt());
        let mut abulk0 = 1.0 + t1 * (s.a0 * t5 + s.b0 / (s.weff + s.b1));
        let mut abulk = abulk0 - t1 * (s.ags * s.a0 * t5 * t5 * t5) * vgste;
        for a in [&mut abulk0, &mut abulk] {
            if a.v < 0.1 {
                *a = (0.2 - *a) / (3.0 - 20.0 * *a);
            }
        }
        let t0 = inv_above(s.keta * vbse);
        abulk = abulk * t0;
        abulk0 = abulk0 * t0;
        // mobility
        let t5 = match s.mobmod {
            2 => vgste / s.tox * (s.ua + s.uc * vbse + s.ub * vgste / s.tox),
            m => {
                let t3 = (vgste + 2.0 * vth) / s.tox;
                if m == 3 {
                    t3 * (s.ua + s.ub * t3) * (1.0 + s.uc * vbse)
                } else {
                    t3 * (s.ua + s.uc * vbse + s.ub * t3)
                }
            }
        };
        let den = if t5.v >= -0.8 { 1.0 + t5 } else { (0.6 + t5) / (7.0 + 10.0 * t5) };
        let ueff = s.u0t / den;
        let esatl = 2.0 * s.vsatt / ueff * leff;
        // saturation voltage
        let wvr = weff * (s.vsatt * s.cox) * rds;
        let lambda = if s.a1 == 0.0 {
            c(s.a2)
        } else if s.a1 > 0.0 {
            let t0 = 1.0 - s.a2;
            let t1 = t0 - s.a1 * vgste - 1e-4;
            s.a2 + t0 - 0.5 * (t1 + (t1.sq() + 4e-4 * t0).sqrt())
        } else {
            let t1 = s.a2 + s.a1 * vgste - 1e-4;
            0.5 * (t1 + (t1.sq() + 4e-4 * s.a2).sqrt())
        };
        let vg2 = vgste + 2.0 * s.vtm;
        let vdsat = if rds.v == 0.0 && lambda.v == 1.0 {
            esatl * vg2 / (abulk * esatl + vg2)
        } else {
            let t9 = abulk * wvr;
            let t0 = 2.0 * abulk * (t9 - 1.0 + 1.0 / lambda);
            let t1 = vg2 * (2.0 / lambda - 1.0) + abulk * esatl + 3.0 * vg2 * t9;
            let t2 = vg2 * (esatl + 2.0 * vg2 * wvr);
            (t1 - (t1.sq() - 2.0 * t0 * t2).sqrt()) / t0
        };
        let t1 = vdsat - vds - s.delta;
        let mut vdse = vdsat - 0.5 * (t1 + (t1.sq() + 4.0 * s.delta * vdsat).sqrt());
        if vds.v == 0.0 {
            vdse = D { v: 0.0, d: [0.0, vdse.d[1], 0.0] };
        }
        let vasat = (esatl + vdsat + 2.0 * wvr * vgste * (1.0 - 0.5 * abulk * vdsat / vg2)) / (2.0 / lambda - 1.0 + wvr * abulk);
        if vdse.v > vds.v {
            vdse = vds;
        }
        let diff = vds - vdse;
        // output resistance
        let vaclm = if s.pclm > 0.0 && diff.v > 1e-10 { leff * (abulk + vgste / esatl) / (s.pclm * abulk * s.litl) * diff } else { c(MAX_EXP) };
        let vadibl = if s.theta_rout > 0.0 {
            let t8 = abulk * vdsat;
            (vg2 - vg2 * t8 / (vg2 + t8)) / s.theta_rout * inv_above(s.pdiblcb * vbse)
        } else {
            c(MAX_EXP)
        };
        let t9 = s.pvag / esatl * vgste;
        let t0 = if t9.v > -0.9 { 1.0 + t9 } else { (0.8 + t9) / (17.0 + 20.0 * t9) };
        let va = vasat + t0 * (vaclm * vadibl / (vaclm + vadibl));
        let ivascbe = if s.pscbe2 > 0.0 {
            if diff.v > s.pscbe1 * s.litl / EXP_T {
                s.pscbe2 / leff * (-s.pscbe1 * s.litl / diff).cr_exp()
            } else {
                c(s.pscbe2 / leff / MAX_EXP)
            }
        } else {
            c(1.0 / MAX_EXP)
        };
        // drain current
        let beta = ueff * (s.cox * weff / leff);
        let gche = beta * vgste * (1.0 - 0.5 * abulk * vdse / vg2) / (1.0 + vdse / esatl);
        let idl = gche * vdse / (1.0 + gche * rds);
        let idsa = idl * (1.0 + diff / va);
        let ids = idsa * (1.0 + diff * ivascbe);
        let a = s.alpha0 + s.alpha1 * leff;
        let isub = if a <= 0.0 || s.beta0 <= 0.0 {
            c(0.0)
        } else if diff.v > s.beta0 / EXP_T {
            a / leff * diff * (-s.beta0 / diff).cr_exp() * idsa
        } else {
            a / leff * MIN_EXP * diff * idsa
        };
        let (qg, qb, qd) = self.charges(vds, vgse, vgst, vth, n, vbse, (phis, sqrt_phis), abulk0);
        Out { ids, isub, qg, qb, qd, vth: vth.v }
    }

    /// Intrinsic gate, bulk and drain charge.
    #[allow(clippy::too_many_arguments)]
    fn charges(&self, vds: D, vgse: D, vgst: D, vth: D, n: D, vbse: D, (phis, sqrt_phis): (D, D), abulk0: D) -> (D, D, D) {
        let s = self;
        let vb = if vbse.v < 0.0 { vbse } else { s.phi - phis };
        let cwl = s.cox * s.wcv * s.lcv;
        // the gate drive of the charge model: its own offset and swing
        let t0 = s.vtm * n * s.noff;
        let x = vgst - s.voffcv;
        let r = x / t0;
        let vg = if r.v > EXP_T {
            x
        } else if r.v < -EXP_T {
            t0 * (1.0 + MIN_EXP).cr_ln()
        } else {
            t0 * (1.0 + r.cr_exp()).cr_ln()
        };
        let vfb = if s.v31 { vth - s.phi - s.k1ox * sqrt_phis } else { c(s.vfbzb) };
        let v3 = vfb - vgse + vb - 0.02;
        let vfbe = vfb - 0.5 * (v3 + (v3.sq() + if vfb.v > 0.0 { 0.08 } else { -0.08 } * vfb).sqrt());
        let mut cacc = c(cwl);
        if s.capmod == 3 {
            // the thickness of the accumulation and depletion charge
            let t = (vgse - vb - vfb) / (1e8 * s.tox) * s.acde;
            let tcen = s.ldeb * if t.v >= EXP_T { c(MAX_EXP) } else if t.v <= -EXP_T { c(MIN_EXP) } else { t.cr_exp() };
            let link = 1e-3 * s.tox;
            let v3 = s.ldeb - tcen - link;
            let tcen = s.ldeb - 0.5 * (v3 + (v3.sq() + 4.0 * link * s.ldeb).sqrt());
            let ccen = EPSSI / tcen;
            cacc = cwl * ccen / (s.cox + ccen);
        }
        let qac = cacc * (vfbe - vfb);
        let t0 = 0.5 * s.k1ox;
        let t3 = vgse - vfbe - vb - vg;
        let t1 = if s.k1ox == 0.0 {
            c(0.0)
        } else if t3.v < 0.0 {
            t0 + t3 / s.k1ox
        } else {
            (t0 * t0 + t3).sqrt()
        };
        let qsub = cacc * s.k1ox * (t1 - t0);
        let abcv = abulk0 * s.acv;
        // capmod 3: the surface potential above 2 phi_B and the thickness of the inversion charge
        let (vgi, cinv) = if s.capmod == 3 {
            let (den, t0) = if s.k1ox <= 0.0 { (0.25 * s.moin * s.vtm, 0.5 * s.sqrt_phi) } else { (s.moin * s.vtm * s.k1ox * s.k1ox, s.k1ox * s.sqrt_phi) };
            let dphi = s.vtm * (1.0 + (2.0 * t0 + vg) * vg / den).cr_ln();
            let t3 = 4.0 * (vth - vfb - s.phi);
            let t = if t3.v >= 0.0 { vg + t3 } else { vg + 1e-20 } / (2e8 * s.tox);
            let tcen = 1.9e-9 / (1.0 + (0.7 * t.cr_ln()).cr_exp());
            let ccen = EPSSI / tcen;
            (vg - dphi, cwl * ccen / (s.cox + ccen))
        } else {
            (vg, c(cwl))
        };
        let vdsat = vgi / abcv;
        let v4 = vdsat - vds - 0.02;
        let mut vdse = vdsat - 0.5 * (v4 + (v4.sq() + 0.08 * vdsat).sqrt());
        if vds.v == 0.0 {
            vdse = D { v: 0.0, d: [0.0, vdse.d[1], 0.0] };
        }
        let t0 = abcv * vdse;
        let t2 = 12.0 * (vgi - 0.5 * t0 + 1e-20);
        let t3 = t0 * vdse / t2;
        let qbi = cinv * (1.0 - abcv) * (0.5 * vdse - t3);
        // capmod 2 counts the bulk part inside the gate charge, capmod 3 adds it below
        let qinv = if s.capmod == 3 { cinv * (vgi - t0 * (0.5 - t0 / t2)) } else { cinv * (vg - 0.5 * vdse + t3) };
        let qs = if s.xpart > 0.5 {
            -cinv * (0.5 * vgi + 0.25 * t0 - 0.5 * t0 * t0 / t2)
        } else if s.xpart < 0.5 {
            let t = t2 / 12.0;
            let p = vgi * (2.0 * t0 * t0 / 3.0 + vgi * (vgi - 4.0 * t0 / 3.0)) - 2.0 * t0 * t0 * t0 / 15.0;
            -0.5 * cinv / (t * t) * p
        } else if s.capmod == 3 {
            -0.5 * qinv
        } else {
            -0.5 * (qinv + qbi)
        };
        let qg = qinv + qac + qsub - if s.capmod == 3 { qbi } else { c(0.0) };
        let qb = qbi - qac - qsub;
        (qg, qb, -(qg + qb + qs))
    }

    /// Overlap charge and capacitance of a gate edge at voltage `v`: the constant part and the lightly doped one.
    fn overlap(&self, v: f64, c0: f64, cl: f64) -> (f64, f64) {
        if cl == 0.0 {
            return (c0 * v, c0);
        }
        let t0 = v + 0.02;
        let t1 = (t0 * t0 + 0.08).sqrt();
        let t2 = 0.5 * (t0 - t1);
        let t4 = (1.0 - 4.0 * t2 / self.ckappa).sqrt();
        ((c0 + cl) * v - cl * (t2 + 0.5 * self.ckappa * (t4 - 1.0)), c0 + cl - cl * (1.0 - 1.0 / t4) * (0.5 - 0.5 * t0 / t1))
    }

    /// Junction `k` (0 source, 1 drain) at bulk voltage `v`: current, conductance, charge, capacitance.
    fn junction(&self, k: usize, v: f64, gmin: f64) -> [f64; 4] {
        let is = self.js[k];
        let (mut i, mut g) = (gmin * v, gmin);
        if is > 0.0 {
            let vj = self.vjm[k];
            if v < vj {
                let e = (v / self.nvtm).cr_exp();
                i += is * (e - 1.0);
                g += is * e / self.nvtm;
            } else {
                let e = is * (vj / self.nvtm).cr_exp();
                i += e - is + e / self.nvtm * (v - vj);
                g += e / self.nvtm;
            }
        }
        let (mut q, mut cap) = (0.0, 0.0);
        for j in 0..3 {
            let (c0, pb, m) = (self.cjb[k][j], self.pb[j], self.mj[j]);
            if c0 == 0.0 {
                continue;
            }
            if v < 0.0 {
                let a = 1.0 - v / pb;
                let s = (-m * a.cr_ln()).cr_exp();
                q += pb * c0 * (1.0 - a * s) / (1.0 - m);
                cap += c0 * s;
            } else {
                q += v * c0 * (1.0 + 0.5 * v * m / pb);
                cap += c0 * (1.0 + v * m / pb);
            }
        }
        [i, g, q, cap]
    }
}

/// Matrix rows: drain, gate, source, bulk, inner drain, inner source.
const TD: usize = 0;
const TG: usize = 1;
const TS: usize = 2;
const TB: usize = 3;
const TDP: usize = 4;
const TSP: usize = 5;

pub struct Bsim3 {
    md: Bsim3Model,
    t: Sz,
    n: [usize; 6],
    pins4: bool,
    /// entries of the 4 x 4 block gate, bulk, inner drain, inner source, then the two resistors
    h: [usize; 16],
    hr: [[usize; 4]; 2],
    st: [usize; 5],
    /// the last limited point: vgs, vds, vbs
    v: [f64; 3],
    von: f64,
    /// what was stamped: slopes and constants of the four inner currents, at the terminal voltages
    g: [[f64; 4]; 4],
    i0: [f64; 4],
    /// channel current and its slopes, for the convergence test
    id: f64,
    gd: [f64; 3],
}

/// Row / column order of the inner block.
const BLOCK: [usize; 4] = [TG, TB, TDP, TSP];

impl Bsim3 {
    pub fn new(p: &Part) -> Bsim3 {
        let md = Bsim3Model::from_part(p);
        let t = md.size();
        let k = |i: usize| p.nets.get(i).copied().unwrap_or(0);
        let pins4 = p.nets.len() >= 4;
        let bulk = if pins4 { k(3) } else { k(2) };
        Bsim3 { t, md, n: [k(0), k(1), k(2), bulk, k(0), k(2)], pins4, h: [0; 16], hr: [[0; 4]; 2], st: [0; 5], v: [0.0; 3], von: 0.0, g: [[0.0; 4]; 4], i0: [0.0; 4], id: 0.0, gd: [0.0; 3] }
    }
    fn ty(&self) -> f64 {
        if self.md.pmos {
            -1.0
        } else {
            1.0
        }
    }
    fn volts(&self, x: &[f64]) -> [f64; 3] {
        let ty = self.ty();
        let s = x[self.n[TSP]];
        [ty * (x[self.n[TG]] - s), ty * (x[self.n[TDP]] - s), ty * (x[self.n[TB]] - s)]
    }
    /// Channel current into the drain and its slopes over vgs, vds, vbs, in either direction; the charges in the order gate, bulk, drain, source.
    fn channel(&self, v: [f64; 3]) -> (f64, [f64; 3], f64, [f64; 3], [D; 4], f64) {
        let [vgs, vds, vbs] = v;
        if vds >= 0.0 {
            let o = self.t.eval(vgs, vds, vbs);
            (o.ids.v, o.ids.d, o.isub.v, o.isub.d, [o.qg, o.qb, o.qd, -(o.qg + o.qb + o.qd)], o.vth)
        } else {
            // source and drain change places: slopes over (vgd, -vds, vbd) go back to (vgs, vds, vbs)
            let o = self.t.eval(vgs - vds, -vds, vbs - vds);
            let back = |d: D| D { v: d.v, d: [d.d[0], -d.d[0] - d.d[1] - d.d[2], d.d[2]] };
            let (i, s) = (back(o.ids), back(o.isub));
            let (qg, qb, qs) = (back(o.qg), back(o.qb), back(o.qd));
            (-i.v, [-i.d[0], -i.d[1], -i.d[2]], s.v, s.d, [qg, qb, -(qg + qb + qs), qs], o.vth)
        }
    }
}

impl Device for Bsim3 {
    fn setup(&mut self, s: &mut Setup) {
        self.n[TDP] = if self.t.rd > 0.0 { s.internal("drain'") } else { self.n[TD] };
        self.n[TSP] = if self.t.rs > 0.0 { s.internal("source'") } else { self.n[TS] };
        for (i, &r) in BLOCK.iter().enumerate() {
            for (j, &k) in BLOCK.iter().enumerate() {
                self.h[4 * i + j] = s.entry(self.n[r], self.n[k]);
            }
        }
        for (k, (a, b)) in [(TD, TDP), (TS, TSP)].into_iter().enumerate() {
            let (a, b) = (self.n[a], self.n[b]);
            self.hr[k] = [s.entry(a, a), s.entry(b, b), s.entry(a, b), s.entry(b, a)];
        }
        for k in &mut self.st {
            *k = s.state_charge();
        }
    }

    fn load(&mut self, cx: &mut LoadCtx) {
        let ty = self.ty();
        let t = &self.t;
        let mut v;
        if cx.init {
            v = [self.t.vth0 + 0.1, 0.1, 0.0];
        } else {
            v = self.volts(cx.x);
            if cx.pred {
                self.v = v;
            }
            // the voltage steps every SPICE MOSFET takes: gate and drain by the threshold, the junctions by their knee
            let o = self.v;
            let von = self.von;
            let (mut vgs, mut vds, mut vbs) = (v[0], v[1], v[2]);
            let mut vgd = vgs - vds;
            if o[1] >= 0.0 {
                vgs = fetlim(vgs, o[0], von);
                vds = vgs - vgd;
                vds = limvds(vds, o[1]);
            } else {
                vgd = fetlim(vgd, o[0] - o[1], von);
                vds = vgs - vgd;
                vds = -limvds(-vds, -o[1]);
                vgs = vgd + vds;
            }
            let vcrit = |is: f64| t.nvtm * (t.nvtm / (std::f64::consts::SQRT_2 * is.max(1e-28))).cr_ln();
            if vds >= 0.0 {
                let (x, l) = pnjlim(vbs, o[2], t.nvtm, vcrit(t.js[0]));
                vbs = x;
                cx.noncon |= l;
            } else {
                let (x, l) = pnjlim(vbs - vds, o[2] - o[1], t.nvtm, vcrit(t.js[1]));
                vbs = x + vds;
                cx.noncon |= l;
            }
            v = [vgs, vds, vbs];
        }
        let [vgs, vds, vbs] = v;
        let (id, gd, isub, gsub, q, von) = self.channel(v);
        // rows gate, bulk, drain, source over the slopes vgs, vds, vbs; the constants at zero voltage
        let mut i = [0.0; 4];
        let mut g = [[0.0; 3]; 4];
        let mut put = |row: usize, cur: f64, d: [f64; 3]| {
            i[row] += cur;
            for k in 0..3 {
                g[row][k] += d[k];
            }
        };
        put(2, id, gd);
        put(3, -id, gd.map(|x| -x));
        // the substrate current flows from the drain side of the channel to the bulk
        let far = if vds >= 0.0 { 2 } else { 3 };
        put(far, isub, gsub);
        put(1, -isub, gsub.map(|x| -x));
        let js = t.junction(0, vbs, cx.gmin);
        let jd = t.junction(1, vbs - vds, cx.gmin);
        let (qos, cos) = t.overlap(vgs, t.cgso, t.cgsl);
        let (qod, cod) = t.overlap(vgs - vds, t.cgdo, t.cgdl);
        // branch charges: gate, bulk and drain of the channel, then the junctions
        let qgb = t.cgbo * (vgs - vbs);
        let branch: [(f64, [f64; 3], usize, usize); 5] = [
            // the channel's gate, bulk and drain charge leave through the source
            (q[0].v, q[0].d, 0, 3),
            (q[1].v, q[1].d, 1, 3),
            (q[2].v, q[2].d, 2, 3),
            // overlap gate to source and gate to drain, gate to bulk
            (qos, [cos, 0.0, 0.0], 0, 3),
            (qod, [cod, -cod, 0.0], 0, 2),
        ];
        let extra: [(f64, [f64; 3], usize, usize); 3] = [(qgb, [t.cgbo, 0.0, -t.cgbo], 0, 1), (js[2], [0.0, 0.0, js[3]], 1, 3), (jd[2], [0.0, -jd[3], jd[3]], 1, 2)];
        // five states: each terminal pair's total charge keeps the number of integrators small
        let mut sum: [(f64, [f64; 3]); 5] = [(0.0, [0.0; 3]); 5];
        const PAIR: [(usize, usize); 5] = [(0, 3), (1, 3), (2, 3), (0, 2), (1, 2)];
        let mut add = |qv: f64, d: [f64; 3], a: usize, b: usize| {
            let k = PAIR.iter().position(|p| *p == (a, b)).unwrap();
            sum[k].0 += qv;
            for j in 0..3 {
                sum[k].1[j] += d[j];
            }
        };
        for (qv, d, a, b) in branch {
            add(qv, d, a, b);
        }
        for (qv, d, a, b) in extra {
            if (a, b) == (0, 1) {
                // gate to bulk as gate to source less bulk to source
                add(qv, d, 0, 3);
                add(-qv, d.map(|x| -x), 1, 3);
            } else {
                add(qv, d, a, b);
            }
        }
        put(1, js[0] + jd[0], [0.0, -jd[1], js[1] + jd[1]]);
        put(3, -js[0], [0.0, 0.0, -js[1]]);
        put(2, -jd[0], [0.0, jd[1], -jd[1]]);
        for k in 0..5 {
            let (cq, a0) = cx.integrate(self.st[k], sum[k].0);
            let d = sum[k].1.map(|x| a0 * x);
            let (a, b) = PAIR[k];
            put(a, cq, d);
            put(b, -cq, d.map(|x| -x));
        }
        self.v = v;
        self.von = von;
        self.id = id;
        self.gd = gd;
        let m = self.md.mult;
        for r in 0..4 {
            let [a, b, e] = g[r];
            // columns gate, bulk, drain, source
            self.g[r] = [m * a, m * e, m * b, -m * (a + b + e)];
            self.i0[r] = ty * m * (i[r] - a * vgs - b * vds - e * vbs);
            for k in 0..4 {
                cx.m[self.h[4 * r + k]] += self.g[r][k];
            }
            cx.rhs[self.n[BLOCK[r]]] -= self.i0[r];
        }
        for (k, r) in [t.rd, t.rs].into_iter().enumerate() {
            if r > 0.0 {
                let y = m / r;
                for (j, s) in [1.0, 1.0, -1.0, -1.0].into_iter().enumerate() {
                    cx.m[self.hr[k][j]] += s * y;
                }
            }
        }
    }

    fn converged(&self, x: &[f64]) -> bool {
        let v = self.volts(x);
        let hat: f64 = self.id + (0..3).map(|k| self.gd[k] * (v[k] - self.v[k])).sum::<f64>();
        let (rt, at) = crate::num::conv_tol();
        (hat - self.id).abs() <= rt * hat.abs().max(self.id.abs()) + at
    }

    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        let mut i = [0.0; 4];
        for r in 0..4 {
            i[r] = self.i0[r] + (0..4).map(|k| self.g[r][k] * x[self.n[BLOCK[k]]]).sum::<f64>();
        }
        let [ig, ib, id, is] = i;
        out[0] = id;
        out[1] = ig;
        if self.pins4 && out.len() >= 4 {
            out[2] = is;
            out[3] = ib;
        } else {
            out[2] = is + ib;
        }
    }

    /// NOIMOD 1: thermal noise 8kT/3 (gm + gds + gmbs), flicker KF Id^AF / (Cox Leff^2 f^EF).
    fn noise(&self, x: &[f64], out: &mut Vec<crate::noise::NoiseSrc>) {
        use crate::noise::NoiseSrc;
        let t = &self.t;
        let temp = t.vtm / KBOQ;
        let m = self.md.mult;
        for (r, name, a, b) in [(t.rd, "rd", TD, TDP), (t.rs, "rs", TS, TSP)] {
            if r > 0.0 {
                out.push(NoiseSrc::thermal(name, self.n[a], self.n[b], m / r, temp));
            }
        }
        let (id, g, ..) = self.channel(self.volts(x));
        let mut s = NoiseSrc::thermal("id", self.n[TDP], self.n[TSP], m * 2.0 / 3.0 * g.iter().sum::<f64>().abs(), temp);
        s.flicker = m * self.md.or("kf", 0.0) * id.abs().cr_powf(self.md.or("af", 1.0)) / (t.cox * t.leff * t.leff);
        s.fexp = self.md.or("ef", 1.0);
        out.push(s);
    }

    fn accept(&mut self, _a: &AcceptCtx) -> bool {
        false
    }

    fn set_temp(&mut self, tc: f64) -> bool {
        self.md.temp = Some(tc + CTOK);
        self.t = self.md.size();
        true
    }

    fn update(&mut self, p: &Part) -> Result<bool, Diag> {
        let md = Bsim3Model::from_part(p);
        let t = md.size();
        if md.pmos != self.md.pmos || (t.rd > 0.0) != (self.t.rd > 0.0) || (t.rs > 0.0) != (self.t.rs > 0.0) {
            return Ok(false);
        }
        self.md = md;
        self.t = t;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(card: &str) -> Sz {
        let kv: serde_json::Map<String, serde_json::Value> = serde_json::from_str(card).unwrap();
        let kv = kv.into_iter().map(|(k, v)| (k, v.as_f64().unwrap())).collect();
        Bsim3Model { pmos: false, kv, mult: 1.0, temp: None, dtemp: 0.0 }.size()
    }

    const CARD: &str = r#"{"tox":4.1e-9,"xj":1e-7,"nch":2.35e17,"vth0":0.38,"k1":0.58,"k2":0.0048,"k3":0.043,"k3b":1.15,"w0":1e-7,"nlx":1.9e-7,"dvt0":1.29,"dvt1":0.36,"dvt2":0.07,
        "u0":280,"ua":-1.2e-9,"ub":2.2e-18,"uc":5.3e-11,"vsat":93668,"a0":1.76,"ags":0.39,"keta":-5e-4,"rdsw":105,"prwg":0.5,"prwb":-0.2,"voff":-0.0955,"nfactor":2.4,"eta0":0.0031,
        "pclm":0.8,"pdiblc1":0.167,"pdiblc2":0.0031,"pvag":0.0039,"alpha0":1e-7,"beta0":20,"xpart":0.5,"cgdo":7e-10,"cgso":7e-10,"w":1e-5,"l":1.8e-7}"#;

    #[test]
    fn slopes_are_the_derivatives_of_current_and_charge() {
        for capmod in [2, 3] {
            let t = model(&CARD.replacen('{', &format!("{{\"capmod\":{capmod},"), 1));
            for vgs in [-0.5, 0.2, 0.45, 1.2, 1.8] {
                for vds in [0.05, 0.6, 1.8] {
                    for vbs in [-1.5, -0.3, 0.2] {
                        let o = t.eval(vgs, vds, vbs);
                        let h = 1e-6;
                        for k in 0..3 {
                            let at = |s: f64| t.eval(vgs + if k == 0 { s } else { 0.0 }, vds + if k == 1 { s } else { 0.0 }, vbs + if k == 2 { s } else { 0.0 });
                            let (p, m) = (at(h), at(-h));
                            for (name, d, a, b, scale) in [("ids", o.ids, p.ids, m.ids, 1e-4), ("qg", o.qg, p.qg, m.qg, 1e-15), ("qb", o.qb, p.qb, m.qb, 1e-15), ("qd", o.qd, p.qd, m.qd, 1e-15)] {
                                let fd = (a.v - b.v) / (2.0 * h);
                                assert!((d.d[k] - fd).abs() < 1e-3 * (fd.abs() + scale), "capmod {capmod} {name} over {k} at {vgs} {vds} {vbs}: {} for {fd}", d.d[k]);
                            }
                        }
                    }
                }
            }
        }
    }
}
