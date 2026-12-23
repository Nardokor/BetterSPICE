//! Diodes, thyristors and protection parts (DEVICES_EXT B2): `bridge`,
//! `diode2`, `esd`, `crd`, `scr`, `triac`, `diac` (diac / sidac / tss),
//! `mov`, `gdt` and the `diode` variant `tvs_bi`.
//!
//! Junctions are exponential diodes with SPICE limiting (common::Led);
//! breakdown and clamp regions are smooth piecewise-linear elements
//! (`Clamp`); thyristor-like parts reuse the latching triac core of `ssr`
//! (fires on its trigger condition, holds until |i| < ih).

use crate::math::CrMath as _;
use super::common::*;
use super::ssr::Triac;
use crate::checks::DcInfo;
use crate::circuit::Part;
use crate::device::{Cap2, Device, DigitalValue, G2};
use crate::diag::Diag;
use crate::engine::{AcceptCtx, LoadCtx, Setup, States};
use crate::num::{sigmoid, softplus};

pub const D2_VARIANTS: &[&str] = &["cc", "ca", "series", "dual"];
pub const ESD_VARIANTS: &[&str] = &["1ch", "2ch", "4ch", "2ch_vbus", "4ch_vbus", "usblc6"];
pub const DIAC_VARIANTS: &[&str] = &["diac", "sidac", "tss"];
pub const GDT_VARIANTS: &[&str] = &["2pin", "3pin"];

pub fn owns(p: &Part) -> bool {
    match p.kind.as_str() {
        "diode" => p.variant.as_deref() == Some("tvs_bi"),
        "bridge" | "diode2" | "esd" | "crd" | "scr" | "triac" | "diac" | "mov" | "gdt" => true,
        _ => false,
    }
}

pub fn pin_names(kind: &str, variant: Option<&str>) -> Option<&'static [&'static str]> {
    Some(match (kind, variant) {
        ("diode", Some("tvs_bi")) => &["anode", "cathode"],
        ("bridge", _) => &["ac1", "ac2", "+", "-"],
        ("diode2", Some("ca")) => &["k1", "k2", "a"],
        ("diode2", Some("series")) => &["a", "mid", "k"],
        ("diode2", Some("dual")) => &["a1", "k1", "a2", "k2"],
        ("diode2", _) => &["a1", "a2", "k"],
        ("esd", Some("1ch")) => &["io", "gnd"],
        ("esd", Some("4ch")) => &["io1", "io2", "io3", "io4", "gnd"],
        ("esd", Some("2ch_vbus")) => &["io1", "io2", "vbus", "gnd"],
        ("esd", Some("4ch_vbus")) => &["io1", "io2", "io3", "io4", "vbus", "gnd"],
        ("esd", Some("usblc6")) => &["io1a", "gnd", "io2a", "io2b", "vbus", "io1b"],
        ("esd", _) => &["io1", "io2", "gnd"],
        ("crd", _) => &["anode", "cathode"],
        ("scr", _) => &["anode", "cathode", "gate"],
        ("triac", _) => &["mt1", "mt2", "gate"],
        ("diac", _) | ("mov", _) => &["a", "b"],
        ("gdt", Some("3pin")) => &["a", "b", "gnd"],
        ("gdt", _) => &["a", "b"],
        _ => return None,
    })
}

pub fn pin_counts(kind: &str, variant: Option<&str>) -> Option<&'static [usize]> {
    Some(match pin_names(kind, variant)?.len() {
        2 => &[2],
        3 => &[3],
        4 => &[4],
        5 => &[5],
        _ => &[6],
    })
}

pub fn specs(kind: &str) -> Option<Vec<Spec>> {
    Some(match kind {
        "bridge" => vec![gt0("vf"), gt0("if_test"), gt0("irated"), gt0("bv"), ge0("cj0")],
        "diode2" => vec![gt0("is"), gt0("n"), ge0("rs"), gt0("bv"), ge0("cj0")],
        "esd" => vec![gt0("vrwm"), gt0("vbr"), gt0("vc"), gt0("ipp"), ge0("cj")],
        "crd" => vec![gt0("ip"), gt0("vk"), gt0("vmax")],
        "scr" => vec![gt0("igt"), gt0("ih"), gt0("vtm"), gt0("itm"), gt0("vgt"), gt0("vdrm"), gt0("dvdt_crit")],
        "triac" => vec![gt0("igt"), gt0("ih"), gt0("ih_neg"), gt0("vtm"), gt0("itm"), gt0("vgt"), gt0("vdrm"), gt0("dvdt_crit")],
        "diac" => vec![gt0("vbo"), ge0("dv"), gt0("ih"), gt0("ron")],
        "mov" => vec![gt0("v1ma"), range("alpha", 2.0, 100.0), ge0("c"), gt0("r_bulk"), gt0("e_max")],
        "gdt" => vec![gt0("v_spark"), gt0("v_arc"), gt0("v_glow"), gt0("i_glow"), gt0("i_hold"), ge0("k_imp")],
        _ => return None,
    })
}

pub fn check_part(p: &Part, out: &mut Vec<Diag>) {
    let allowed: &[&str] = match p.kind.as_str() {
        "diode2" => D2_VARIANTS,
        "esd" => ESD_VARIANTS,
        "diac" => DIAC_VARIANTS,
        "gdt" => GDT_VARIANTS,
        _ => return,
    };
    if let Some(v) = p.variant.as_deref() {
        if !allowed.contains(&v) {
            out.push(variant_err(p, allowed));
        }
    }
    if p.kind == "triac" {
        if let Some(q) = p.str("quadrants") {
            if q.is_empty() || !q.chars().all(|c| matches!(c, '1'..='4')) {
                out.push(param_err(
                    p,
                    "quadrants",
                    format!("{} (triac) parameter quadrants = {q} must list the trigger quadrants, e.g. 123 or 1234.", p.id),
                    format!("Set {} quadrants to digits 1 to 4.", p.id),
                ));
            }
        }
    }
}

pub fn dc_info(p: &Part) -> Option<DcInfo> {
    let n = p.pins.len();
    Some(DcInfo { groups: vec![(0..n).collect()], vbranches: vec![], ibranches: vec![], optional: vec![] })
}

// ----------------------------------------------------------- clamp element

/// i = (sp(v - vp) - sp(-v - vn)) / r + g v; sp = smooth relu (corner w).
/// vp / vn = INFINITY disables a side.
#[derive(Clone, Copy, Debug, Default)]
pub struct Clamp {
    na: usize,
    nb: usize,
    g2: G2,
    pub vp: f64,
    pub vn: f64,
    pub r: f64,
    pub g: f64,
    w: f64,
}

fn sp(x: f64, w: f64) -> (f64, f64) {
    (w * softplus(x / w), sigmoid(x / w))
}

impl Clamp {
    pub fn new(a: usize, b: usize, vp: f64, vn: f64, r: f64) -> Clamp {
        Clamp { na: a, nb: b, g2: G2::default(), vp, vn, r: r.max(1e-6), g: 1e-12, w: 0.02 }
    }
    pub fn setup(&mut self, s: &mut Setup) {
        self.g2 = G2::new(s, self.na, self.nb);
    }
    fn iv(&self, v: f64) -> (f64, f64) {
        let (mut i, mut d) = (self.g * v, self.g);
        if self.vp.is_finite() {
            let (a, da) = sp(v - self.vp, self.w);
            i += a / self.r;
            d += da / self.r;
        }
        if self.vn.is_finite() {
            let (a, da) = sp(-v - self.vn, self.w);
            i -= a / self.r;
            d += da / self.r;
        }
        (i, d)
    }
    pub fn load(&self, cx: &mut LoadCtx) {
        let v = self.g2.v(cx.x);
        let (i, g) = self.iv(v);
        self.g2.conductance(cx, g);
        self.g2.current(cx, i - g * v);
    }
    pub fn current(&self, x: &[f64]) -> f64 {
        self.iv(self.g2.v(x)).0
    }
}

/// A set of junctions and clamps between pin pairs; pin currents summed.
pub struct Network {
    nets: Vec<usize>,
    /// (diode, anode pin, cathode pin)
    diodes: Vec<(Led, usize, usize)>,
    clamps: Vec<(Clamp, usize, usize)>,
    caps: Vec<(Cap2, f64, usize, usize)>,
    links: Vec<(G2, usize, usize)>,
    diags: Vec<Diag>,
    /// bridge: rated average output current (W_RATING), its running average and the part id
    irated: f64,
    iavg: f64,
    id: String,
}

impl Network {
    fn new(p: &Part) -> Network {
        Network { nets: p.nets.clone(), diodes: Vec::new(), clamps: Vec::new(), caps: Vec::new(), links: Vec::new(), diags: Vec::new(), irated: f64::INFINITY, iavg: 0.0, id: p.id.clone() }
    }
    fn diode(&mut self, a: usize, k: usize, vf: f64, ifv: f64, n: f64) {
        self.diodes.push((Led::new(self.nets[a], self.nets[k], vf, ifv, n), a, k));
    }
    fn clamp(&mut self, a: usize, b: usize, vp: f64, vn: f64, r: f64) {
        self.clamps.push((Clamp::new(self.nets[a], self.nets[b], vp, vn, r), a, b));
    }
    fn cap(&mut self, a: usize, b: usize, c: f64) {
        if c > 0.0 {
            self.caps.push((Cap2::default(), c, a, b));
        }
    }

    pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
        let mut n = Network::new(p);
        let var = p.variant.as_deref();
        match p.kind.as_str() {
            "diode" => {
                // bidirectional TVS: breakdown at +-bv with rdyn, no forward region
                let bv = p.num("bv", 6.8);
                n.clamp(0, 1, bv, bv, p.num("rdyn", 0.5));
                n.cap(0, 1, p.num("cj0", 100e-12));
            }
            "bridge" => {
                // vf: forward voltage of each diode at if_test (datasheet VF @ IF)
                let (vf1, ift) = (p.num("vf", 1.0), p.num("if_test", 1.0));
                n.irated = p.num("irated", 2.0);
                let bv = p.num("bv", 1000.0);
                for (a, k) in [(0, 2), (1, 2), (3, 0), (3, 1)] {
                    n.diode(a, k, vf1, ift, 1.8);
                    n.clamp(a, k, f64::INFINITY, bv, 1.0);
                    n.cap(a, k, p.num("cj0", 20e-12));
                }
            }
            "diode2" => {
                if var.is_some_and(|v| !D2_VARIANTS.contains(&v)) {
                    return Err(variant_err(p, D2_VARIANTS));
                }
                let schottky = p.str("kind") == Some("schottky");
                let (vf, ift, nn, bv) = if schottky { (0.4, 10e-3, 1.05, 30.0) } else { (0.75, 10e-3, 1.8, 75.0) };
                let bv = p.num("bv", bv);
                let pairs: &[(usize, usize)] = match var {
                    Some("ca") => &[(2, 0), (2, 1)],
                    Some("series") => &[(0, 1), (1, 2)],
                    Some("dual") => &[(0, 1), (2, 3)],
                    _ => &[(0, 2), (1, 2)],
                };
                for &(a, k) in pairs {
                    if p.has("is") {
                        let d = Led::with_is(p.nets[a], p.nets[k], p.num("is", 1e-14), p.num("n", 1.0));
                        n.diodes.push((d, a, k));
                    } else {
                        n.diode(a, k, vf, ift, p.num("n", nn));
                    }
                    n.clamp(a, k, f64::INFINITY, bv, 1.0);
                    n.cap(a, k, p.num("cj0", 2e-12));
                }
            }
            "esd" => {
                if var.is_some_and(|v| !ESD_VARIANTS.contains(&v)) {
                    return Err(variant_err(p, ESD_VARIANTS));
                }
                let names = pin_names("esd", var).unwrap();
                let idx = |s: &str| names.iter().position(|x| *x == s);
                let gnd = idx("gnd").unwrap();
                let vbus = idx("vbus");
                // VBR and VC follow the working voltage unless given (6.5 V / 12 V at the 5 V default)
                let vrwm = p.num("vrwm", 5.0);
                let (vbr, vc, ipp) = (p.num("vbr", 1.3 * vrwm), p.num("vc", 2.4 * vrwm), p.num("ipp", 5.0));
                let rdyn = ((vc - vbr) / ipp).max(1e-3);
                let cj = p.num("cj", 1e-12);
                let ios: Vec<usize> = names.iter().enumerate().filter(|(_, s)| s.starts_with("io") && !s.ends_with('b')).map(|(k, _)| k).collect();
                for &io in &ios {
                    match vbus {
                        Some(vb) => {
                            n.diode(io, vb, 0.7, 10e-3, 1.5);
                            n.diode(gnd, io, 0.7, 10e-3, 1.5);
                        }
                        None => {
                            // TVS io -> gnd: forward diode below gnd, breakdown above vbr
                            n.diode(gnd, io, 0.7, 10e-3, 1.5);
                            n.clamp(io, gnd, vbr, f64::INFINITY, rdyn);
                        }
                    }
                    n.cap(io, gnd, cj);
                }
                if let Some(vb) = vbus {
                    n.clamp(vb, gnd, vbr, f64::INFINITY, rdyn);
                    n.diode(gnd, vb, 0.7, 10e-3, 1.5);
                }
                // usblc6: io1a == io1b, io2a == io2b inside
                if var == Some("usblc6") {
                    n.links.push((G2::default(), idx("io1a").unwrap(), idx("io1b").unwrap()));
                    n.links.push((G2::default(), idx("io2a").unwrap(), idx("io2b").unwrap()));
                }
            }
            _ => unreachable!(),
        }
        Ok(Box::new(n))
    }
}

impl Device for Network {
    fn setup(&mut self, s: &mut Setup) {
        for (d, _, _) in self.diodes.iter_mut() {
            d.setup(s);
        }
        for (c, _, _) in self.clamps.iter_mut() {
            c.setup(s);
        }
        for (c, _, a, b) in self.caps.iter_mut() {
            *c = Cap2::new(s, self.nets[*a], self.nets[*b]);
        }
        for (g, a, b) in self.links.iter_mut() {
            *g = G2::new(s, self.nets[*a], self.nets[*b]);
        }
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        for (d, _, _) in self.diodes.iter_mut() {
            d.load(cx);
        }
        for (c, _, _) in &self.clamps {
            c.load(cx);
        }
        for (c, v, _, _) in &self.caps {
            c.load(cx, *v);
        }
        for (g, _, _) in &self.links {
            g.conductance(cx, 1e6);
        }
    }
    fn converged(&self, x: &[f64]) -> bool {
        self.diodes.iter().all(|d| d.0.converged(x))
    }
    fn accept(&mut self, a: &AcceptCtx) -> bool {
        // bridge: the output current is half the sum of the diode currents (two conduct at a time); IF(AV) is an
        // average rating, so a 0.2 s running mean is compared, not the capacitor-charging peaks
        if self.irated.is_finite() {
            let i = 0.5 * self.diodes.iter().map(|d| d.0.current(a.x).abs()).sum::<f64>();
            let k = if a.dc { 1.0 } else { ((a.t - a.t_prev) / 0.2).clamp(0.0, 1.0) };
            self.iavg += (i - self.iavg) * k;
            if self.iavg > self.irated {
                self.diags.push(rating(&self.id, "average output current", self.iavg, "A", "irated", self.irated, a.t));
                self.irated = f64::INFINITY;
            }
        }
        false
    }
    fn pin_currents(&self, x: &[f64], st: &States, out: &mut [f64]) {
        for v in out.iter_mut() {
            *v = 0.0;
        }
        for (d, a, k) in &self.diodes {
            let i = d.current(x);
            out[*a] += i;
            out[*k] -= i;
        }
        for (c, a, b) in &self.clamps {
            let i = c.current(x);
            out[*a] += i;
            out[*b] -= i;
        }
        for (c, _, a, b) in &self.caps {
            let i = c.current(st);
            out[*a] += i;
            out[*b] -= i;
        }
        for (g, a, b) in &self.links {
            let i = g.v(x) * 1e6;
            out[*a] += i;
            out[*b] -= i;
        }
    }
    fn take_diags(&mut self) -> Vec<Diag> {
        std::mem::take(&mut self.diags)
    }
}

// --------------------------------------------------------------------- crd

pub struct Crd {
    a: usize,
    k: usize,
    g2: G2,
    rev: Led,
    ip: f64,
    vk: f64,
    /// voltage of the last linearization (Newton step limiting)
    vlast: f64,
}

impl Crd {
    pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
        Ok(Box::new(Crd { a: p.nets[0], k: p.nets[1], g2: G2::default(), rev: Led::new(p.nets[1], p.nets[0], 0.7, 10e-3, 1.5), ip: p.num("ip", 10e-3), vk: p.num("vk", 2.5), vlast: 0.0 }))
    }
    fn iv(&self, v: f64) -> (f64, f64) {
        if v <= 0.0 {
            return (1e-9 * v, 1e-9);
        }
        let t = (1.3 * v / self.vk).cr_tanh();
        let dt = 1.3 / self.vk * (1.0 - t * t);
        let f = 1.0 + v / 1000.0;
        (self.ip * t * f, self.ip * (dt * f + t / 1000.0))
    }
}

impl Device for Crd {
    fn setup(&mut self, s: &mut Setup) {
        self.g2 = G2::new(s, self.a, self.k);
        self.rev.setup(s);
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        let mut v = self.g2.v(cx.x);
        // in regulation the curve is flat (tanh saturated): a jump of ip (live slider) or of the
        // supply linearizes there with a slope of ~ip/1000 V and Newton overshoots by hundreds of
        // volts; move at most 1.5 knee voltages per iteration while the forward side is involved
        let step = 1.5 * self.vk;
        if !cx.init && (v > 0.0 || self.vlast > 0.0) && (v - self.vlast).abs() > step {
            v = self.vlast + step * (v - self.vlast).signum();
            cx.noncon = true;
        }
        // the slope drops from ip 1.3 / vk to 1 nS at 0 V: a step from the forward side across
        // zero sees an open device next and bounces back; approach zero from above instead
        if !cx.init && v <= 0.0 && self.vlast > 1e-3 * self.vk {
            v = 0.1 * self.vlast;
            cx.noncon = true;
        }
        self.vlast = v;
        let (i, g) = self.iv(v);
        self.g2.conductance(cx, g.max(1e-12));
        self.g2.current(cx, i - g.max(1e-12) * v);
        self.rev.load(cx);
    }
    fn converged(&self, x: &[f64]) -> bool {
        (self.g2.v(x) - self.vlast).abs() <= 1e-6 + 1e-3 * self.vk && self.rev.converged(x)
    }
    fn update(&mut self, p: &Part) -> Result<bool, Diag> {
        self.ip = p.num("ip", 10e-3);
        self.vk = p.num("vk", 2.5);
        Ok(true)
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        let i = self.iv(self.g2.v(x)).0 - self.rev.current(x);
        out[0] = i;
        out[1] = -i;
    }
    fn readouts(&self, x: &[f64], out: &mut Vec<(&'static str, f64)>) {
        out.push(("i", self.iv(self.g2.v(x)).0 - self.rev.current(x)));
        out.push(("in_reg", (self.g2.v(x) > self.vk) as u8 as f64));
    }
}

// --------------------------------------------------- thyristors (scr, triac)

/// gdt: the impulse spark-over takes dv/dt as the secant over this fixed window of accepted history, so the firing
/// level does not depend on the solver step (a secant over the last step is noise at the nanosecond steps that locate
/// the firing, and the frequency of a relaxation oscillator moved with the step).
const GDT_DVDT_WIN: f64 = 100e-9;
/// gdt: steps per turn-on / turn-off edge. The conductance moves over ten decades inside one edge; without this limit
/// the solver crossed it in a few large steps and the extinction level depended on the step.
const GDT_EDGE_STEPS: f64 = 50.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ThyKind {
    Scr,
    Triac,
    Diac,
    Gdt,
}

pub struct Thyristor {
    id: String,
    kind: ThyKind,
    main: Triac,
    /// Gate junctions (scr: g -> k; triac: g <-> mt1 both ways).
    gates: Vec<(Led, f64)>,
    a: usize,
    b: usize,
    gpin: Option<usize>,
    igt: f64,
    vdrm: f64,
    dvdt: f64,
    /// triac: the trigger quadrants 1 to 4 (v, ig): (+,+) (+,-) (-,-) (-,+)
    quads: [bool; 4],
    v_prev: f64,
    t_prev: f64,
    v_spark: f64,
    k_imp: f64,
    cap: Option<(Cap2, f64)>,
    third: Option<Box<Thyristor>>,
    fired_n: u32,
    diags: Vec<Diag>,
    /// gdt: glow voltage below i_glow, arc voltage above (arc: present mode)
    v_glow: f64,
    v_arc: f64,
    i_glow: f64,
    arc: bool,
    /// gdt: accepted (t, v) points covering the last `GDT_DVDT_WIN`, oldest first.
    hist: std::collections::VecDeque<(f64, f64)>,
}

impl Thyristor {
    pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
        Ok(Box::new(Self::make(p, 0, 1)?))
    }
    fn make(p: &Part, ia: usize, ib: usize) -> Result<Thyristor, Diag> {
        let n = &p.nets;
        let (kind, main, gates, gpin, igt) = match p.kind.as_str() {
            "scr" => {
                let (vtm, itm) = (p.num("vtm", 1.4), p.num("itm", 5.0));
                let mut t = Triac::new(n[0], n[1], 0.3 * vtm / itm, 1e9, 0.7 * vtm, p.num("ih", 5e-3), None);
                t.unidirectional = true;
                let g = Led::new(n[2], n[1], p.num("vgt", 0.8), p.num("igt", 200e-6), 1.5);
                (ThyKind::Scr, t, vec![(g, 1.0)], Some(2), p.num("igt", 200e-6))
            }
            "triac" => {
                let (vtm, itm) = (p.num("vtm", 1.5), p.num("itm", 10.0));
                // main terminals: mt2 (pin 1) -> mt1 (pin 0)
                let mut t = Triac::new(n[1], n[0], 0.3 * vtm / itm, 1e9, 0.7 * vtm, p.num("ih", 15e-3), None);
                t.ih_neg = p.num("ih_neg", t.ih);
                let (vgt, igt) = (p.num("vgt", 1.0), p.num("igt", 10e-3));
                let g1 = Led::new(n[2], n[0], vgt, igt, 1.5);
                let g2 = Led::new(n[0], n[2], vgt, igt, 1.5);
                (ThyKind::Triac, t, vec![(g1, 1.0), (g2, -1.0)], Some(2), igt)
            }
            "diac" => {
                let v = p.variant.as_deref().unwrap_or("diac");
                if !DIAC_VARIANTS.contains(&v) {
                    return Err(variant_err(p, DIAC_VARIANTS));
                }
                let vbo = p.num("vbo", match v {
                    "sidac" => 120.0,
                    "tss" => 58.0,
                    _ => 32.0,
                });
                let von = if v == "diac" { vbo - p.num("dv", 6.0) } else { 2.0 };
                let ron = p.num("ron", if v == "diac" { 5.0 } else { 0.5 });
                let ih = p.num("ih", if v == "diac" { 1e-4 } else { 0.05 });
                (ThyKind::Diac, Triac::new(n[0], n[1], ron, 1e9, von, ih, None), vec![], None, vbo)
            }
            _ => {
                let v = p.variant.as_deref().unwrap_or("2pin");
                if !GDT_VARIANTS.contains(&v) {
                    return Err(variant_err(p, GDT_VARIANTS));
                }
                let t = Triac::new(n[ia], n[ib], 0.5, 1e10, p.num("v_arc", 15.0), p.num("i_hold", 0.1), None);
                (ThyKind::Gdt, t, vec![], None, 0.0)
            }
        };
        let mut th = Thyristor {
            id: p.id.clone(),
            kind,
            main,
            gates,
            a: n[ia],
            b: n[ib],
            gpin,
            igt,
            vdrm: p.num("vdrm", 600.0),
            dvdt: p.num("dvdt_crit", 50e6),
            quads: ['1', '2', '3', '4'].map(|q| p.str("quadrants").unwrap_or("123").contains(q)),
            v_prev: 0.0,
            t_prev: 0.0,
            v_spark: p.num("v_spark", 90.0),
            k_imp: p.num("k_imp", 0.1),
            cap: (kind == ThyKind::Gdt).then(|| (Cap2::default(), 1e-12)),
            third: None,
            fired_n: 0,
            diags: Vec::new(),
            v_glow: p.num("v_glow", 0.7 * p.num("v_spark", 90.0)),
            v_arc: p.num("v_arc", 15.0),
            i_glow: p.num("i_glow", 0.5),
            arc: false,
            hist: std::collections::VecDeque::new(),
        };
        if kind == ThyKind::Gdt {
            // a fired gap starts in glow
            th.main.vtm = th.v_glow;
        }
        if kind == ThyKind::Gdt && p.nets.len() == 3 && ia == 0 && ib == 1 {
            // 3pin: a - gnd and b - gnd gaps
            th = Self::make(p, 0, 2)?;
            th.third = Some(Box::new(Self::make(p, 1, 2)?));
        }
        Ok(th)
    }
    /// gdt mode wanted at (x, t): arc above i_glow, back to glow below i_glow / 2.
    fn glow_arc(&self, x: &[f64], t: f64) -> bool {
        if self.kind != ThyKind::Gdt || !self.main.on() {
            return false;
        }
        let i = self.main.current_at(x, t).abs();
        if self.arc {
            i > 0.5 * self.i_glow
        } else {
            i > self.i_glow
        }
    }
    fn gate_i(&self, x: &[f64]) -> f64 {
        self.gates.iter().map(|(g, s)| s * g.current(x)).sum()
    }
    /// Main-terminal voltage (a - b; triac: mt2 - mt1).
    fn vmain(&self, x: &[f64]) -> f64 {
        if self.kind == ThyKind::Triac {
            x[self.b] - x[self.a]
        } else {
            x[self.a] - x[self.b]
        }
    }
    fn trigger(&self, x: &[f64], t: f64) -> bool {
        let v = self.vmain(x);
        match self.kind {
            ThyKind::Scr => {
                let ig = self.gate_i(x);
                let dvdt = if t > self.t_prev { (v - self.v_prev) / (t - self.t_prev) } else { 0.0 };
                (ig >= self.igt && v > 0.0) || v > self.vdrm || dvdt > self.dvdt
            }
            ThyKind::Triac => {
                let ig = self.gate_i(x);
                let quad = match (v < 0.0, ig < 0.0) {
                    (false, false) => 0,
                    (false, true) => 1,
                    (true, true) => 2,
                    (true, false) => 3,
                };
                (ig.abs() >= self.igt && self.quads[quad]) || v.abs() > self.vdrm
            }
            ThyKind::Diac => v.abs() > self.igt,
            ThyKind::Gdt => {
                let dvdt = self.dvdt_window(v, t).abs();
                let vs = self.v_spark * (1.0 + self.k_imp * (dvdt / 100.0).max(1.0).cr_log10());
                v.abs() > vs
            }
        }
    }
    /// gdt: dv/dt of the gap voltage `v` at time `t` as (v(t) - v(t - W)) / W, with v(t - W) interpolated between the
    /// accepted points (and the point (t, v) itself). Steps longer than W give the secant over the step; a history
    /// shorter than W gives the secant from its oldest point.
    fn dvdt_window(&self, v: f64, t: f64) -> f64 {
        let tw = t - GDT_DVDT_WIN;
        let (mut tb, mut vb) = (t, v);
        for &(ta, va) in self.hist.iter().rev() {
            if ta >= tb {
                return 0.0;
            }
            if ta <= tw {
                let vw = va + (vb - va) * (tw - ta) / (tb - ta);
                return (v - vw) / GDT_DVDT_WIN;
            }
            (tb, vb) = (ta, va);
        }
        if t > tb {
            (v - vb) / (t - tb)
        } else {
            0.0
        }
    }
    /// gdt: an accepted point joins the history; points older than the window (but the one that spans its start) go.
    fn push_hist(&mut self, t: f64, v: f64, dc: bool) {
        if dc || self.hist.back().is_some_and(|&(tl, _)| t < tl) {
            self.hist.clear();
        }
        if self.hist.back().is_some_and(|&(tl, _)| t == tl) {
            self.hist.pop_back();
        }
        self.hist.push_back((t, v));
        while self.hist.len() > 2 && self.hist[1].0 <= t - GDT_DVDT_WIN {
            self.hist.pop_front();
        }
    }
    /// gdt: largest next step from `t` (`GDT_EDGE_STEPS` per edge while a turn-on or turn-off edge moves).
    fn edge_step_limit(&self, t: f64) -> f64 {
        let e = &self.main.edge;
        let own = if e.moving(t) && t >= e.t0 { e.tr / GDT_EDGE_STEPS } else { f64::INFINITY };
        self.third.as_ref().map_or(own, |x| own.min(x.edge_step_limit(t)))
    }
}

impl Device for Thyristor {
    fn setup(&mut self, s: &mut Setup) {
        self.main.setup(s);
        for (g, _) in self.gates.iter_mut() {
            g.setup(s);
        }
        if let Some((c, _)) = self.cap.as_mut() {
            *c = Cap2::new(s, self.a, self.b);
        }
        if let Some(t) = self.third.as_mut() {
            t.setup(s);
        }
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        self.main.load(cx);
        for (g, _) in self.gates.iter_mut() {
            g.load(cx);
        }
        if let Some((c, v)) = &self.cap {
            c.load(cx, *v);
        }
        if let Some(t) = self.third.as_mut() {
            t.load(cx);
        }
    }
    fn converged(&self, x: &[f64]) -> bool {
        self.gates.iter().all(|g| g.0.converged(x))
    }
    fn event(&self, a: &AcceptCtx) -> bool {
        if a.dc {
            return false;
        }
        let cmd = self.trigger(a.x, a.t);
        self.main.event(a.x, a.t, cmd) || self.third.as_ref().is_some_and(|t| t.event(a)) || self.glow_arc(a.x, a.t) != self.arc
    }
    fn accept(&mut self, a: &AcceptCtx) -> bool {
        let cmd = self.trigger(a.x, a.t);
        let was = self.main.on();
        let mut ch = self.main.accept(a.x, a.t, cmd, a.dc);
        if !was && self.main.on() {
            self.fired_n += 1;
        }
        if self.kind == ThyKind::Gdt {
            let arc = self.main.on() && self.glow_arc(a.x, a.t);
            if arc != self.arc {
                self.arc = arc;
                self.main.vtm = if arc { self.v_arc } else { self.v_glow };
                ch = true;
            }
        }
        self.v_prev = self.vmain(a.x);
        if a.uic && self.kind == ThyKind::Scr {
            // `.tran ... uic`: every node is at 0 V and no operating point was solved, so the all-zero point is not a
            // previous accepted point of the transient. The first step from it is an ideal-source step, not a dv/dt
            // the part was driven through: a negative-infinite t_prev makes the first secant zero (it used to be
            // 12 V / h, which exceeded dvdt_crit whenever the first step was short - the maximum step decided the
            // latch). A gdt keeps the all-zero point in its history: its impulse ratio only raises the spark-over
            // inside the 100 ns window, and the gap then fires at the DC level as it does from an operating point.
            self.t_prev = f64::NEG_INFINITY;
        } else {
            self.t_prev = a.t;
        }
        if self.kind == ThyKind::Gdt {
            self.push_hist(a.t, self.v_prev, a.dc);
        }
        if let Some(t) = self.third.as_mut() {
            ch |= t.accept(a);
        }
        ch
    }
    fn has_breakpoints(&self) -> bool {
        true
    }
    fn next_breakpoint(&self, t: f64) -> f64 {
        let b = self.main.next_breakpoint(t);
        self.third.as_ref().map_or(b, |x| b.min(x.next_breakpoint(t)))
    }
    fn has_step_limit(&self) -> bool {
        self.kind == ThyKind::Gdt
    }
    fn step_limit(&self, t: f64) -> f64 {
        self.edge_step_limit(t)
    }
    fn pin_currents(&self, x: &[f64], st: &States, out: &mut [f64]) {
        for v in out.iter_mut() {
            *v = 0.0;
        }
        let i = self.main.current(x);
        match self.kind {
            ThyKind::Triac => {
                // main: mt2 -> mt1
                out[1] += i;
                out[0] -= i;
                let ig1 = self.gates[0].0.current(x);
                let ig2 = self.gates[1].0.current(x);
                out[2] += ig1 - ig2;
                out[0] += ig2 - ig1;
            }
            ThyKind::Scr => {
                out[0] += i;
                out[1] -= i;
                let ig = self.gates[0].0.current(x);
                out[2] += ig;
                out[1] -= ig;
            }
            ThyKind::Diac => {
                out[0] += i;
                out[1] -= i;
            }
            ThyKind::Gdt => {
                let ic = self.cap.as_ref().map_or(0.0, |c| c.0.current(st));
                if let Some(t) = &self.third {
                    // gaps a - gnd (this) and b - gnd (third)
                    let i2 = t.main.current(x) + t.cap.as_ref().map_or(0.0, |c| c.0.current(st));
                    out[0] += i + ic;
                    out[2] -= i + ic + i2;
                    out[1] += i2;
                } else {
                    out[0] += i + ic;
                    out[1] -= i + ic;
                }
            }
        }
        let _ = self.gpin;
    }
    fn readouts(&self, _x: &[f64], out: &mut Vec<(&'static str, f64)>) {
        out.push(("state", if self.kind == ThyKind::Gdt && self.arc { 2.0 } else { self.main.on() as u8 as f64 }));
    }
    fn digital(&self, out: &mut Vec<DigitalValue>) {
        out.push(DigitalValue::bit("on", self.main.on()));
    }
    fn take_diags(&mut self) -> Vec<Diag> {
        let _ = &self.id;
        std::mem::take(&mut self.diags)
    }
    fn save(&self) -> Vec<f64> {
        // a latched SCR / triac / gas tube keeps conducting across a topology edit
        let mut v = vec![self.arc as u8 as f64, self.fired_n as f64, self.v_prev, self.t_prev, self.main.vtm];
        self.main.save_into(&mut v);
        if let Some(t) = &self.third {
            v.extend(t.save());
        }
        v
    }
    fn restore(&mut self, s: &[f64]) {
        if s.len() < 8 {
            return;
        }
        self.arc = s[0] != 0.0;
        self.fired_n = s[1] as u32;
        (self.v_prev, self.t_prev, self.main.vtm) = (s[2], s[3], s[4]);
        self.hist.clear();
        if self.kind == ThyKind::Gdt {
            self.hist.push_back((self.t_prev, self.v_prev));
        }
        self.main.restore_from(s, 5);
        if let Some(t) = self.third.as_mut() {
            t.restore(&s[8..]);
        }
    }
}

// --------------------------------------------------------------------- mov

pub struct Mov {
    id: String,
    a: usize,
    b: usize,
    m: usize,
    g2: G2,
    gb: G2,
    c: Cap2,
    cv: f64,
    v1: f64,
    alpha: f64,
    rb: f64,
    e_max: f64,
    vlast: f64,
    energy: f64,
    p_acc: f64,
    warned: bool,
    diags: Vec<Diag>,
}

impl Mov {
    pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
        Ok(Box::new(Mov {
            id: p.id.clone(),
            a: p.nets[0],
            b: p.nets[1],
            m: 0,
            g2: G2::default(),
            gb: G2::default(),
            c: Cap2::default(),
            cv: p.num("c", 100e-12),
            v1: p.num("v1ma", 470.0),
            alpha: p.num("alpha", 30.0),
            rb: p.num("r_bulk", 1.0),
            e_max: p.num("e_max", 10.0),
            vlast: 0.0,
            energy: 0.0,
            p_acc: 0.0,
            warned: false,
            diags: Vec::new(),
        }))
    }
    /// i = 1 mA sign(v) (|v|/v1)^alpha and its derivative.
    fn iv(&self, v: f64) -> (f64, f64) {
        let a = v.abs().max(1e-30);
        let x = (self.alpha * (a / self.v1).cr_ln()).min(80.0);
        let i = 1e-3 * x.cr_exp();
        (i * v.signum() + 1e-12 * v, self.alpha * i / a + 1e-12)
    }
}

impl Device for Mov {
    fn setup(&mut self, s: &mut Setup) {
        self.m = s.internal("core");
        self.g2 = G2::new(s, self.m, self.b);
        self.gb = G2::new(s, self.a, self.m);
        self.c = Cap2::new(s, self.a, self.b);
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        let mut v = self.g2.v(cx.x);
        // limit the step in the conducting region to two exponential scales (v1 / alpha)
        let vt = self.v1 / self.alpha;
        if v.abs() > 0.9 * self.v1 && (v - self.vlast).abs() > 2.0 * vt {
            v = self.vlast + 2.0 * vt * (v - self.vlast).signum();
            cx.noncon = true;
        }
        self.vlast = v;
        let (i, g) = self.iv(v);
        self.g2.conductance(cx, g);
        self.g2.current(cx, i - g * v);
        self.gb.conductance(cx, 1.0 / self.rb);
        self.c.load(cx, self.cv);
    }
    fn converged(&self, x: &[f64]) -> bool {
        (self.g2.v(x) - self.vlast).abs() < 1e-3 * self.v1 / self.alpha
    }
    fn accept(&mut self, a: &AcceptCtx) -> bool {
        let v = self.g2.v(a.x);
        let p = v * self.iv(v).0;
        let h = a.t - a.t_prev;
        if !a.dc && h > 0.0 {
            self.energy += 0.5 * (p + self.p_acc) * h;
        }
        self.p_acc = p;
        if !self.warned && self.energy > self.e_max {
            self.warned = true;
            self.diags.push(rating(&self.id, "absorbed energy", self.energy, "J", "e_max", self.e_max, a.t));
        }
        false
    }
    fn pin_currents(&self, x: &[f64], st: &States, out: &mut [f64]) {
        let i = self.gb.v(x) / self.rb + self.c.current(st);
        out[0] = i;
        out[1] = -i;
    }
    fn readouts(&self, _x: &[f64], out: &mut Vec<(&'static str, f64)>) {
        out.push(("energy", self.energy));
    }
    fn take_diags(&mut self) -> Vec<Diag> {
        std::mem::take(&mut self.diags)
    }
    fn save(&self) -> Vec<f64> {
        vec![self.energy, self.p_acc, self.warned as u8 as f64]
    }
    fn restore(&mut self, s: &[f64]) {
        if let [e, p, w, ..] = *s {
            self.energy = e;
            self.p_acc = p;
            self.warned = w != 0.0;
        }
    }
}

/// Builds every part this module owns.
pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
    match p.kind.as_str() {
        "diode" | "bridge" | "diode2" | "esd" => Network::build(p),
        "crd" => Crd::build(p),
        "mov" => Mov::build(p),
        _ => Thyristor::build(p),
    }
}
