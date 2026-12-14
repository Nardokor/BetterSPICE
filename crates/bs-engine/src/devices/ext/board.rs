//! Board-level parts: batteries by chemistry (B14, refines `battery`),
//! supercapacitor (B1 `cap` variant), simple exact passives from B1
//! (`rnet`, `strain`, `ferrite`, `cap3`, `cmc`, `jumper`, `net_tie`) and the
//! pass-through items of B12 (`conn`, `tp`, `mhole`, `fiducial`).
//!
//! Pass-through pins have no element: they never count as a DC path and
//! never raise E_UNCONNECTED_PIN. Mating connectors (`mate`) need the
//! netlister to join pins and are not handled here.

use crate::math::CrMath as _;
use super::common::*;
use crate::checks::DcInfo;
use crate::circuit::Part;
use crate::device::{Cap2, Device, G2};
use crate::diag::{eng, Diag};
use crate::engine::{AcceptCtx, LoadCtx, Setup, States};
use std::f64::consts::PI;

pub const BAT_VARIANTS: &[&str] = &["liion", "lifepo4", "nimh", "alkaline", "coin", "leadacid", "lipo_pack"];
pub const CONN_VARIANTS: &[&str] = &["1xN", "2xN", "usb_c", "usb_micro", "usb_a", "barrel", "trs", "trs_sw", "rj45", "sma", "microsd", "bat_holder", "banana"];
pub const JUMPER_VARIANTS: &[&str] = &["open", "closed", "3way", "link0"];
pub const RNET_VARIANTS: &[&str] = &["iso2", "iso4", "iso8", "bus4", "bus8"];

const NUM: &[&str] = &[
    "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16", "17", "18", "19", "20", "21", "22", "23", "24", "25", "26", "27", "28", "29", "30",
    "31", "32", "33", "34", "35", "36", "37", "38", "39", "40", "41", "42", "43", "44", "45", "46", "47", "48", "49", "50", "51", "52", "53", "54", "55", "56", "57", "58",
    "59", "60", "61", "62", "63", "64", "65", "66", "67", "68", "69", "70", "71", "72", "73", "74", "75", "76", "77", "78", "79", "80",
];
const COUNT_1_40: &[usize] = &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40];
const COUNT_2_80: &[usize] = &[2, 4, 6, 8, 10, 12, 14, 16, 18, 20, 22, 24, 26, 28, 30, 32, 34, 36, 38, 40, 42, 44, 46, 48, 50, 52, 54, 56, 58, 60, 62, 64, 66, 68, 70, 72, 74, 76, 78, 80];

fn conn_pins(v: Option<&str>) -> &'static [&'static str] {
    match v {
        Some("2xN") => NUM,
        Some("usb_c") => &["VBUS", "GND", "CC1", "CC2", "D+", "D-", "SBU1", "SBU2", "SHIELD"],
        Some("usb_micro") => &["VBUS", "D-", "D+", "ID", "GND", "SHIELD"],
        Some("usb_a") => &["VBUS", "D-", "D+", "GND", "SHIELD"],
        Some("barrel") => &["TIP", "SLEEVE", "SW"],
        Some("trs") => &["T", "R", "S"],
        Some("trs_sw") => &["T", "R", "S", "TN", "RN"],
        Some("rj45") => &["1", "2", "3", "4", "5", "6", "7", "8", "SHIELD"],
        Some("sma") => &["SIG", "GND"],
        Some("microsd") => &["DAT2", "DAT3", "CMD", "VDD", "CLK", "VSS", "DAT0", "DAT1", "CD", "SHIELD"],
        Some("bat_holder") => &["+", "-"],
        Some("banana") => &["P"],
        _ => &NUM[..40],
    }
}

fn rnet_pins(v: Option<&str>) -> &'static [&'static str] {
    match v {
        Some("iso2") => &["a1", "b1", "a2", "b2"],
        Some("iso8") => &["a1", "b1", "a2", "b2", "a3", "b3", "a4", "b4", "a5", "b5", "a6", "b6", "a7", "b7", "a8", "b8"],
        Some("bus4") => &["com", "r1", "r2", "r3", "r4"],
        Some("bus8") => &["com", "r1", "r2", "r3", "r4", "r5", "r6", "r7", "r8"],
        _ => &["a1", "b1", "a2", "b2", "a3", "b3", "a4", "b4"],
    }
}

pub fn owns(p: &Part) -> bool {
    match p.kind.as_str() {
        "battery" => p.variant.is_some(),
        "cap" => p.variant.as_deref() == Some("supercap"),
        "conn" | "tp" | "mhole" | "fiducial" | "net_tie" | "jumper" | "rnet" | "strain" | "ferrite" | "cap3" | "cmc" => true,
        _ => false,
    }
}

pub fn pin_names(kind: &str, variant: Option<&str>) -> Option<&'static [&'static str]> {
    Some(match kind {
        "battery" if variant.is_some() => &["+", "-"],
        "conn" => conn_pins(variant),
        "tp" => &["tp"],
        "mhole" => {
            if variant == Some("np") {
                &["anchor"]
            } else {
                &["mh"]
            }
        }
        "fiducial" => &["anchor"],
        "net_tie" => {
            if variant == Some("3") {
                &["a", "b", "c"]
            } else {
                &["a", "b"]
            }
        }
        "jumper" => {
            if variant == Some("3way") {
                &["a", "b", "c"]
            } else {
                &["a", "b"]
            }
        }
        "rnet" => rnet_pins(variant),
        "strain" | "ferrite" => &["a", "b"],
        "cap3" => &["in", "out", "gnd"],
        "cmc" => &["a1", "b1", "a2", "b2"],
        _ => return None,
    })
}

pub fn pin_counts(kind: &str, variant: Option<&str>) -> Option<&'static [usize]> {
    let n = pin_names(kind, variant)?.len();
    Some(match (kind, variant) {
        ("conn", None) | ("conn", Some("1xN")) => COUNT_1_40,
        ("conn", Some("2xN")) => COUNT_2_80,
        _ => &COUNT_1_40[n - 1..n],
    })
}

pub fn specs(kind: &str) -> Option<Vec<Spec>> {
    Some(match kind {
        "conn" => vec![range("n", 1.0, 40.0), ge0("r_contact")],
        "jumper" => vec![range("state", 0.0, 1.0), gt0("r")],
        "rnet" => vec![gt0("r"), ge0("tol")],
        "strain" => vec![gt0("r0"), any("gf"), any("strain")],
        "ferrite" => vec![gt0("z100"), ge0("dcr"), gt0("irated"), gt0("f_srf")],
        "cap3" => vec![gt0("c"), ge0("l_thru"), ge0("rdc")],
        "cmc" => vec![gt0("l"), range("k", 0.0, 1.0), ge0("dcr"), gt0("irated")],
        "tp" | "mhole" | "fiducial" | "net_tie" => vec![],
        _ => return None,
    })
}

pub fn check_part(p: &Part, out: &mut Vec<Diag>) {
    let allowed: &[&str] = match p.kind.as_str() {
        "battery" => BAT_VARIANTS,
        "conn" => CONN_VARIANTS,
        "jumper" => JUMPER_VARIANTS,
        "rnet" => RNET_VARIANTS,
        _ => return,
    };
    if let Some(v) = p.variant.as_deref() {
        if !allowed.contains(&v) && !(p.kind == "battery" && v.is_empty()) {
            out.push(variant_err(p, allowed));
        }
    }
}

pub fn dc_info(p: &Part) -> Option<DcInfo> {
    let n = p.pins.len();
    let all: Vec<usize> = (0..n).collect();
    let d = |groups: Vec<Vec<usize>>, optional: Vec<usize>| Some(DcInfo { groups, vbranches: vec![], ibranches: vec![], optional });
    match p.kind.as_str() {
        "conn" | "tp" | "mhole" | "fiducial" => d(vec![], all),
        "net_tie" | "jumper" | "strain" | "ferrite" => d(vec![all], vec![]),
        "cap3" => d(vec![vec![0, 1]], vec![]),
        "cmc" => d(vec![vec![0, 1], vec![2, 3]], vec![]),
        "rnet" => {
            if p.variant.as_deref().is_some_and(|v| v.starts_with("bus")) {
                d(vec![all], vec![])
            } else {
                d((0..n / 2).map(|k| vec![2 * k, 2 * k + 1]).collect(), vec![])
            }
        }
        _ => None,
    }
}

// ----------------------------------------------------------------- battery

/// Open-circuit voltage per cell at soc = 0, 0.1, ... 1.
fn ocv_table(v: &str) -> [f64; 11] {
    match v {
        "lifepo4" => [2.5, 3.0, 3.2, 3.25, 3.28, 3.3, 3.31, 3.32, 3.33, 3.35, 3.6],
        "nimh" => [1.0, 1.15, 1.2, 1.22, 1.24, 1.25, 1.26, 1.28, 1.3, 1.33, 1.4],
        "alkaline" => [0.9, 1.1, 1.2, 1.25, 1.3, 1.35, 1.4, 1.45, 1.5, 1.55, 1.6],
        "coin" => [2.0, 2.6, 2.8, 2.85, 2.9, 2.92, 2.95, 2.97, 3.0, 3.05, 3.2],
        "leadacid" => [1.75, 1.9, 1.95, 1.98, 2.0, 2.03, 2.06, 2.08, 2.1, 2.12, 2.15],
        _ => [3.0, 3.45, 3.6, 3.68, 3.74, 3.79, 3.84, 3.9, 3.97, 4.07, 4.2],
    }
}

/// Battery: open-circuit voltage (from the state of charge) in series with `r` and a polarisation network
/// `r1 || c1`. The network is folded into the series branch instead of an internal node: over a step h it is
/// exactly r1 (1 - e^(-h/τ)) plus its decayed voltage vp e^(-h/τ) (τ = r1 c1, piecewise-constant current), so a
/// 2000 F c1 at a nanosecond step no longer puts a 1e12 S companion conductance next to the load (that made
/// the matrix singular in round-off).
pub struct Battery {
    id: String,
    a: usize,
    b: usize,
    g: G2,
    /// polarisation voltage across r1 || c1 at the last accepted point
    vp: f64,
    /// the branch as last loaded: conductance and EMF (ocv + decayed vp), for the currents of that solution
    g_last: f64,
    emf_last: f64,
    r: f64,
    r1: f64,
    c1v: f64,
    table: [f64; 11],
    /// the part's own open-circuit voltage curve (`ocv`: [[soc, volts per cell]]), used instead of the chemistry table
    curve: Option<crate::devices::curve::Curve>,
    cells: f64,
    cap_as: f64,
    soc: f64,
    /// `soc` as last given in the part: a live edit of another key must not reset the charge
    soc_param: f64,
    /// variant and every parameter but `soc`, as built
    rest: (Option<String>, serde_json::Map<String, serde_json::Value>),
    v_fixed: Option<f64>,
    i_acc: f64,
    warned: bool,
    diags: Vec<Diag>,
}

impl Battery {
    pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
        Ok(Box::new(Self::make(p)?))
    }
    /// The open-circuit voltage the netlist export writes: the pack voltage at the part's own `soc` (the chemistry
    /// table or its `ocv` curve times `cells`), or None when `v` pins it (the plain `v` source is written then).
    pub fn export_ocv(p: &Part) -> Option<f64> {
        if p.has("v") {
            return None;
        }
        Self::make(p).ok().map(|b| b.ocv(b.soc))
    }
    fn make(p: &Part) -> Result<Battery, Diag> {
        let v = p.variant.as_deref().unwrap_or("liion");
        if !BAT_VARIANTS.contains(&v) {
            return Err(variant_err(p, BAT_VARIANTS));
        }
        let cells = p.num("cells", if v == "lipo_pack" { 3.0 } else { 1.0 });
        Ok(Battery {
            id: p.id.clone(),
            a: p.nets[0],
            b: p.nets[1],
            g: G2::default(),
            vp: 0.0,
            g_last: 0.0,
            emf_last: 0.0,
            r: p.num("r", if v == "coin" { 15.0 } else { 0.05 }).max(1e-4),
            r1: p.num("r1", 0.02).max(0.0),
            c1v: p.num("c1", 2000.0).max(0.0),
            table: ocv_table(v),
            curve: crate::devices::curve::Curve::read(p, "ocv"),
            cells,
            cap_as: p.num("capacity_ah", 2.0) * 3600.0,
            soc: p.num("soc", 0.8).clamp(0.0, 1.0),
            soc_param: p.num("soc", 0.8),
            rest: Self::rest(p),
            v_fixed: p.has("v").then(|| p.num("v", 3.7)),
            i_acc: 0.0,
            warned: false,
            diags: Vec::new(),
        })
    }
    fn rest(p: &Part) -> (Option<String>, serde_json::Map<String, serde_json::Value>) {
        let mut m = p.p.clone();
        m.remove("soc");
        (p.variant.clone(), m)
    }
    /// Pack open-circuit voltage at state of charge s.
    pub fn ocv(&self, s: f64) -> f64 {
        if let Some(v) = self.v_fixed {
            return v;
        }
        if let Some(c) = &self.curve {
            return self.cells * c.at(s.clamp(0.0, 1.0));
        }
        let x = s.clamp(0.0, 1.0) * 10.0;
        let k = (x.floor() as usize).min(9);
        let f = x - k as f64;
        self.cells * (self.table[k] + f * (self.table[k + 1] - self.table[k]))
    }
    fn i(&self, x: &[f64]) -> f64 {
        // current into + (charging positive)
        (x[self.a] - x[self.b] - self.emf_last) * self.g_last
    }
    /// e^(-h/τ) of the polarisation network over a step h (0 = settled: DC, or no capacitance).
    fn decay(&self, h: f64) -> f64 {
        let tau = self.r1 * self.c1v;
        if h > 0.0 && tau > 0.0 {
            (-h / tau).cr_exp()
        } else {
            0.0
        }
    }
}

impl Device for Battery {
    fn setup(&mut self, s: &mut Setup) {
        self.g = G2::new(s, self.a, self.b);
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        let e = if cx.ag0 != 0.0 { self.decay(cx.h) } else { 0.0 };
        let g = 1.0 / (self.r + self.r1 * (1.0 - e));
        let emf = self.ocv(self.soc) * cx.srcfact + self.vp * e;
        self.g.conductance(cx, g);
        // i(a -> b) = g (va - vb - emf)
        self.g.current(cx, -g * emf);
        self.g_last = g;
        self.emf_last = emf;
    }
    fn accept(&mut self, a: &AcceptCtx) -> bool {
        // the step just taken (not "since this device was built": a rebuild keeps t)
        let h = a.t - a.t_prev;
        if a.uic {
            // `.tran ... uic`: every node at 0 V and no operating point, so i_now is not a settled current. The
            // polarisation network starts uncharged (ngspice: its capacitor has no ic) and no current came before.
            self.vp = 0.0;
            self.i_acc = 0.0;
            return false;
        }
        let i_now = self.i(a.x);
        // polarisation voltage: exact for the step's current (settles to i r1 at DC)
        let e = if a.dc { 0.0 } else { self.decay(h) };
        self.vp = self.vp * e + i_now * self.r1 * (1.0 - e);
        if !a.dc && h > 0.0 && self.v_fixed.is_none() {
            let i = 0.5 * (i_now + self.i_acc);
            self.soc = (self.soc + i * h / self.cap_as).clamp(0.0, 1.0);
        }
        self.i_acc = i_now;
        if !self.warned && self.v_fixed.is_none() {
            let v = a.x[self.a] - a.x[self.b];
            let cut = self.cells * self.curve.as_ref().map_or(self.table[0], |c| c.at(0.0));
            if v < cut {
                self.warned = true;
                self.diags.push(
                    Diag::warning(
                        wcodes::W_RATING,
                        format!("{} terminal voltage {} is below its cut-off {} (soc {:.0} %).", self.id, eng(v, "V"), eng(cut, "V"), self.soc * 100.0),
                        format!("Recharge {} or reduce the load.", self.id),
                    )
                    .with_parts([self.id.clone()])
                    .at_time(a.t),
                );
            }
        }
        false
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        let i = self.i(x);
        out[0] = i;
        out[1] = -i;
    }
    fn readouts(&self, x: &[f64], out: &mut Vec<(&'static str, f64)>) {
        out.push(("soc", self.soc));
        out.push(("v", x[self.a] - x[self.b]));
    }
    fn ui_state(&self, _x: &[f64]) -> f64 {
        self.soc
    }
    fn take_diags(&mut self) -> Vec<Diag> {
        std::mem::take(&mut self.diags)
    }
    fn save(&self) -> Vec<f64> {
        vec![self.soc, self.i_acc, self.warned as u8 as f64, self.vp]
    }
    fn restore(&mut self, s: &[f64]) {
        if let [soc, i, w, ..] = *s {
            self.soc = soc;
            self.i_acc = i;
            self.warned = w != 0.0;
        }
        if let Some(&vp) = s.get(3) {
            self.vp = vp;
        }
    }
    fn update(&mut self, p: &Part) -> Result<bool, Diag> {
        // live state-of-charge slider: only when soc itself was edited
        let soc = p.num("soc", 0.8);
        if soc != self.soc_param {
            self.soc_param = soc;
            self.soc = soc.clamp(0.0, 1.0);
        }
        // anything else (r, r1, c1, capacity, cells, v, chemistry) rebuilds the model; the charge is kept
        if Self::rest(p) != self.rest {
            return Ok(false);
        }
        Ok(true)
    }
}

// ---------------------------------------------------------------- supercap

pub struct Supercap {
    a: usize,
    b: usize,
    n1: usize,
    n2: usize,
    ge: G2,
    g2r: G2,
    gl: G2,
    c1: Cap2,
    c2: Cap2,
    c: f64,
    esr: f64,
    r2: f64,
    c2v: f64,
    rleak: f64,
}

impl Supercap {
    pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
        let c = p.num("c", 1.0);
        let esr = p.num("esr", 0.1).max(1e-6);
        Ok(Box::new(Supercap {
            a: p.nets[0],
            b: p.nets[1],
            n1: 0,
            n2: 0,
            ge: G2::default(),
            g2r: G2::default(),
            gl: G2::default(),
            c1: Cap2::default(),
            c2: Cap2::default(),
            c,
            esr,
            r2: p.num("r2", 10.0 * esr),
            c2v: p.num("c2", 0.1 * c),
            rleak: p.num("rleak", f64::INFINITY),
        }))
    }
}

impl Device for Supercap {
    fn setup(&mut self, s: &mut Setup) {
        self.n1 = s.internal("esr");
        self.n2 = s.internal("slow branch");
        self.ge = G2::new(s, self.a, self.n1);
        self.c1 = Cap2::new(s, self.n1, self.b);
        self.g2r = G2::new(s, self.a, self.n2);
        self.c2 = Cap2::new(s, self.n2, self.b);
        self.gl = G2::new(s, self.a, self.b);
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        self.ge.conductance(cx, 1.0 / self.esr);
        self.c1.load(cx, self.c);
        self.g2r.conductance(cx, 1.0 / self.r2);
        self.c2.load(cx, self.c2v);
        if self.rleak.is_finite() {
            self.gl.conductance(cx, 1.0 / self.rleak);
        }
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        let mut i = self.ge.v(x) / self.esr + self.g2r.v(x) / self.r2;
        if self.rleak.is_finite() {
            i += self.gl.v(x) / self.rleak;
        }
        out[0] = i;
        out[1] = -i;
    }
    fn readouts(&self, x: &[f64], out: &mut Vec<(&'static str, f64)>) {
        let v = x[self.a] - x[self.b];
        out.push(("v", v));
        out.push(("energy", 0.5 * self.c * v * v));
    }
}

// ------------------------------------------------------- pass-through etc.

pub struct PassThrough;

impl Device for PassThrough {
    fn setup(&mut self, _s: &mut Setup) {}
    fn load(&mut self, _cx: &mut LoadCtx) {}
    fn pin_currents(&self, _x: &[f64], _st: &States, out: &mut [f64]) {
        for v in out.iter_mut() {
            *v = 0.0;
        }
    }
}

/// Fixed resistors between pin pairs (rnet, strain, net_tie).
pub struct Resistors {
    pairs: Vec<(usize, usize, f64, G2)>,
    nets: Vec<usize>,
}

impl Resistors {
    pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
        let n = p.pins.len();
        let mut pairs = Vec::new();
        match p.kind.as_str() {
            "rnet" => {
                if p.variant.as_deref().is_some_and(|v| !RNET_VARIANTS.contains(&v)) {
                    return Err(variant_err(p, RNET_VARIANTS));
                }
                let r = p.num("r", 10e3);
                if p.variant.as_deref().is_some_and(|v| v.starts_with("bus")) {
                    for k in 1..n {
                        pairs.push((0, k, r, G2::default()));
                    }
                } else {
                    for k in 0..n / 2 {
                        pairs.push((2 * k, 2 * k + 1, r, G2::default()));
                    }
                }
            }
            "strain" => {
                let r = p.num("r0", 350.0) * (1.0 + p.num("gf", 2.0) * p.num("strain", 0.0) * 1e-6);
                pairs.push((0, 1, r, G2::default()));
            }
            _ => {
                // net_tie: merged nets, a micro-ohm link
                for k in 1..n {
                    pairs.push((0, k, 1e-6, G2::default()));
                }
            }
        }
        Ok(Box::new(Resistors { pairs, nets: p.nets.clone() }))
    }
}

impl Device for Resistors {
    fn setup(&mut self, s: &mut Setup) {
        for (a, b, _, g) in self.pairs.iter_mut() {
            *g = G2::new(s, self.nets[*a], self.nets[*b]);
        }
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        for (_, _, r, g) in &self.pairs {
            g.conductance(cx, 1.0 / r);
        }
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        for v in out.iter_mut() {
            *v = 0.0;
        }
        for (a, b, r, g) in &self.pairs {
            let i = g.v(x) / r;
            out[*a] += i;
            out[*b] -= i;
        }
    }
    fn update(&mut self, p: &Part) -> Result<bool, Diag> {
        if p.kind == "strain" {
            self.pairs[0].2 = p.num("r0", 350.0) * (1.0 + p.num("gf", 2.0) * p.num("strain", 0.0) * 1e-6);
            return Ok(true);
        }
        Ok(false)
    }
}

/// Solder jumper: contact(r, 1e12); 3way joins c to a (state 0) or b (1).
pub struct Jumper {
    contacts: Vec<(Contact, usize, usize, u32)>,
    state: u32,
    want: u32,
}

impl Jumper {
    pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
        let v = p.variant.as_deref().unwrap_or("open");
        if !JUMPER_VARIANTS.contains(&v) {
            return Err(variant_err(p, JUMPER_VARIANTS));
        }
        let r = p.num("r", 1e-3);
        let st = p.num("state", if matches!(v, "closed" | "link0") { 1.0 } else { 0.0 }).round() as u32;
        let n = &p.nets;
        let contacts = if v == "3way" {
            vec![(Contact::new(n[2], n[0], r, 1e12, T_EDGE, st == 0), 2, 0, 0), (Contact::new(n[2], n[1], r, 1e12, T_EDGE, st == 1), 2, 1, 1)]
        } else {
            vec![(Contact::new(n[0], n[1], r, 1e12, T_EDGE, st == 1), 0, 1, 1)]
        };
        Ok(Box::new(Jumper { contacts, state: st, want: st }))
    }
}

impl Device for Jumper {
    fn setup(&mut self, s: &mut Setup) {
        for c in self.contacts.iter_mut() {
            c.0.setup(s);
        }
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        for c in &self.contacts {
            c.0.load(cx);
        }
    }
    fn accept(&mut self, a: &AcceptCtx) -> bool {
        let mut ch = false;
        if self.want != self.state {
            self.state = self.want;
            for c in self.contacts.iter_mut() {
                let on = c.3 == self.state;
                if a.dc {
                    c.0.set_now(on);
                } else {
                    c.0.go(a.t, on, 0.0);
                }
            }
            ch = true;
        }
        for c in self.contacts.iter_mut() {
            ch |= c.0.accept(a.t);
        }
        ch
    }
    fn has_breakpoints(&self) -> bool {
        true
    }
    fn next_breakpoint(&self, t: f64) -> f64 {
        self.contacts.iter().map(|c| c.0.next_breakpoint(t)).fold(f64::INFINITY, f64::min)
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        for v in out.iter_mut() {
            *v = 0.0;
        }
        for (c, a, b, _) in &self.contacts {
            let i = c.current(x);
            out[*a] += i;
            out[*b] -= i;
        }
    }
    fn readouts(&self, _x: &[f64], out: &mut Vec<(&'static str, f64)>) {
        out.push(("state", self.state as f64));
    }
    fn ui_state(&self, _x: &[f64]) -> f64 {
        self.state as f64
    }
    fn update(&mut self, p: &Part) -> Result<bool, Diag> {
        self.want = p.num("state", self.state as f64).round() as u32;
        Ok(true)
    }
}

/// Ferrite bead: dcr + (L || Rp || Cp), L and Rp derate with DC bias.
pub struct Ferrite {
    a: usize,
    b: usize,
    m: usize,
    gdcr: G2,
    lb: Coil,
    grp: G2,
    cp: Cap2,
    dcr: f64,
    l: f64,
    rp: f64,
    cpv: f64,
    irated: f64,
    i_acc: f64,
}

impl Ferrite {
    pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
        let z = p.num("z100", 600.0);
        let l = z / (2.0 * PI * 100e6);
        let fsrf = p.num("f_srf", 1e9);
        Ok(Box::new(Ferrite {
            a: p.nets[0],
            b: p.nets[1],
            m: 0,
            gdcr: G2::default(),
            lb: Coil::new(0, p.nets[1], 0.0, l),
            grp: G2::default(),
            cp: Cap2::default(),
            dcr: p.num("dcr", 0.15).max(1e-6),
            l,
            rp: 1.5 * z,
            cpv: 1.0 / ((2.0 * PI * fsrf).cr_powi(2) * l),
            irated: p.num("irated", 0.5),
            i_acc: 0.0,
        }))
    }
    fn derate(&self) -> f64 {
        1.0 / (1.0 + (self.i_acc / self.irated).cr_powi(2))
    }
}

impl Device for Ferrite {
    fn setup(&mut self, s: &mut Setup) {
        self.m = s.internal("bead");
        self.gdcr = G2::new(s, self.a, self.m);
        self.lb.a = self.m;
        self.lb.setup(s, "bead");
        self.grp = G2::new(s, self.m, self.b);
        self.cp = Cap2::new(s, self.m, self.b);
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        let d = self.derate();
        self.gdcr.conductance(cx, 1.0 / self.dcr);
        self.lb.load_l(cx, self.l * d);
        self.grp.conductance(cx, 1.0 / (self.rp * d));
        self.cp.load(cx, self.cpv);
    }
    fn accept(&mut self, a: &AcceptCtx) -> bool {
        // DC bias from the current through the bead (quasi-static)
        let i = (self.gdcr.v(a.x) / self.dcr).abs();
        let ch = (i - self.i_acc).abs() > 0.05 * self.irated;
        if ch {
            self.i_acc = i;
        }
        ch && a.dc
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        let i = self.gdcr.v(x) / self.dcr;
        out[0] = i;
        out[1] = -i;
    }
    fn readouts(&self, x: &[f64], out: &mut Vec<(&'static str, f64)>) {
        let i = self.gdcr.v(x) / self.dcr;
        out.push(("i", i));
        out.push(("load", i.abs() / self.irated));
    }
}

/// Feed-through capacitor: in - out through rdc + l_thru (split in halves), c from the midpoint to gnd.
pub struct Cap3 {
    n: [usize; 3],
    m: usize,
    l1: Coil,
    l2: Coil,
    c: Cap2,
    cv: f64,
}

impl Cap3 {
    pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
        let (r, l) = (p.num("rdc", 0.01), p.num("l_thru", 2e-9));
        Ok(Box::new(Cap3 {
            n: [p.nets[0], p.nets[1], p.nets[2]],
            m: 0,
            l1: Coil::new(p.nets[0], 0, 0.5 * r, 0.5 * l),
            l2: Coil::new(0, p.nets[1], 0.5 * r, 0.5 * l),
            c: Cap2::default(),
            cv: p.num("c", 100e-9),
        }))
    }
}

impl Device for Cap3 {
    fn setup(&mut self, s: &mut Setup) {
        self.m = s.internal("mid");
        self.l1.b = self.m;
        self.l2.a = self.m;
        self.l1.setup(s, "in half");
        self.l2.setup(s, "out half");
        self.c = Cap2::new(s, self.m, self.n[2]);
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        self.l1.load(cx);
        self.l2.load(cx);
        self.c.load(cx, self.cv);
    }
    fn pin_currents(&self, x: &[f64], st: &States, out: &mut [f64]) {
        out[0] = self.l1.i(x);
        out[1] = -self.l2.i(x);
        out[2] = -self.c.current(st);
    }
}

/// Common-mode choke: two coupled windings a1 -> b1, a2 -> b2 (dots at ak).
pub struct Cmc {
    n: [usize; 4],
    w: [Coil; 2],
    m: f64,
    l: f64,
    h: [usize; 2],
    st: [usize; 2],
}

impl Cmc {
    pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
        // a curve entered from the datasheet runs as the fitted network (cmc_curve.rs)
        if super::cmc_curve::has_curve(p) {
            return super::cmc_curve::CmcCurve::build(p);
        }
        let l = p.num("l", 1e-3);
        let dcr = p.num("dcr", 0.05);
        let n = [p.nets[0], p.nets[1], p.nets[2], p.nets[3]];
        Ok(Box::new(Cmc { n, w: [Coil::new(n[0], n[1], dcr, 0.0), Coil::new(n[2], n[3], dcr, 0.0)], m: p.num("k", 0.995) * l, l, h: [0; 2], st: [0; 2] }))
    }
}

impl Device for Cmc {
    fn setup(&mut self, s: &mut Setup) {
        // windings as branches with zero self-L in Coil; the coupled flux is stamped here
        self.w[0].setup(s, "winding 1");
        self.w[1].setup(s, "winding 2");
        self.h = [s.entry(self.w[0].br, self.w[1].br), s.entry(self.w[1].br, self.w[0].br)];
        self.st = [s.state_flux(), s.state_flux()];
        let _ = self.n;
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        self.w[0].load(cx);
        self.w[1].load(cx);
        let (i1, i2) = (cx.x[self.w[0].br], cx.x[self.w[1].br]);
        let f1 = self.l * i1 + self.m * i2;
        let f2 = self.m * i1 + self.l * i2;
        let (c1, ag0) = cx.integrate(self.st[0], f1);
        let (c2, _) = cx.integrate(self.st[1], f2);
        cx.m[self.w[0].h_br_br()] -= ag0 * self.l;
        cx.m[self.w[1].h_br_br()] -= ag0 * self.l;
        cx.m[self.h[0]] -= ag0 * self.m;
        cx.m[self.h[1]] -= ag0 * self.m;
        cx.rhs[self.w[0].br] += c1 - ag0 * f1;
        cx.rhs[self.w[1].br] += c2 - ag0 * f2;
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        let (i1, i2) = (self.w[0].i(x), self.w[1].i(x));
        out[0] = i1;
        out[1] = -i1;
        out[2] = i2;
        out[3] = -i2;
    }
    fn readouts(&self, x: &[f64], out: &mut Vec<(&'static str, f64)>) {
        let (i1, i2) = (self.w[0].i(x), self.w[1].i(x));
        out.push(("i_cm", 0.5 * (i1 + i2)));
        out.push(("i_dm", 0.5 * (i1 - i2)));
    }
}

/// Builds every board part this module owns.
pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
    match p.kind.as_str() {
        "battery" => Battery::build(p),
        "cap" => Supercap::build(p),
        "conn" | "tp" | "mhole" | "fiducial" => {
            if p.kind == "conn" && p.variant.as_deref().is_some_and(|v| !CONN_VARIANTS.contains(&v)) {
                return Err(variant_err(p, CONN_VARIANTS));
            }
            Ok(Box::new(PassThrough))
        }
        // net_tie: the netlister merges its pins into one net
        "net_tie" => Ok(Box::new(PassThrough)),
        "rnet" | "strain" => Resistors::build(p),
        "jumper" => Jumper::build(p),
        "ferrite" => Ferrite::build(p),
        "cap3" => Cap3::build(p),
        _ => Cmc::build(p),
    }
}
