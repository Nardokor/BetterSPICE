//! Controller and driver ICs (DEVICES.md "Controller and driver ICs"):
//! `gatedrv`, `hbridge`, `supervisor`, `pwmctl`, `ledctl`, `chgctl`.
//!
//! All of them switch for real (no averaging): logic inputs and comparators
//! are located with `event` (the engine shrinks the step onto the crossing),
//! the state changes in `accept`, outputs move over a short smooth edge
//! (`Edge`, start and end are breakpoints) behind their source / sink
//! resistance, and clocks put their ticks on breakpoints.
//!
//! Output stages are Norton drives referenced to their own supply pins
//! (`Drive`): a gate output takes its current from VDD / VB and returns it to
//! GND / HS, so KCL holds at the part and bootstrap capacitors discharge into
//! the gate they drive. Unused inputs have 1 Mohm pull-downs (EN pull-ups),
//! so a pin left open is defined.

use crate::math::CrMath as _;
use super::common::*;
use crate::checks::DcInfo;
use crate::circuit::Part;
use crate::device::{Cap2, Device, DigitalValue, Edge, G2};
use crate::diag::{codes, Diag};
use crate::engine::{AcceptCtx, LoadCtx, Setup, States};

pub const TYPES: &[&str] = &["gatedrv", "hbridge", "supervisor", "pwmctl", "ledctl", "chgctl", "uc384x"];
pub const GATEDRV_VARIANTS: &[&str] = &["low", "high_boot", "half_bridge", "isolated"];
pub const HBRIDGE_VARIANTS: &[&str] = &["pwm_dir", "in1_in2"];
pub const SUP_VARIANTS: &[&str] = &["reset", "uvlo", "window"];
pub const PWM_VARIANTS: &[&str] = &["vmode", "cmode", "hyst", "cot", "pfc_tm", "llc", "qr"];
pub const LED_VARIANTS: &[&str] = &["buck_cc", "boost_cc"];
pub const CHG_VARIANTS: &[&str] = &["cccv", "float"];

pub fn owns(kind: &str) -> bool {
    TYPES.contains(&kind)
}

const P_GD_LOW: &[&str] = &["IN", "VDD", "GND", "OUT"];
const P_GD_HB: &[&str] = &["IN", "VDD", "GND", "HO", "HS", "VB"];
const P_GD_HALF: &[&str] = &["HIN", "LIN", "VDD", "GND", "HO", "HS", "LO", "VB"];
/// the isolated driver's names, in the `high_boot` order (HO = OUT, HS = GND2, VB = VDD2)
const P_GD_ISO: &[&str] = &["IN", "VDD1", "GND1", "OUT", "GND2", "VDD2"];
const P_HB: &[&str] = &["VM", "GND", "IN1", "IN2", "OUT1", "OUT2"];
const P_SUP: &[&str] = &["VIN", "GND", "OUT"];
const P_PWM: &[&str] = &["VIN", "GND", "FB", "COMP", "CS", "GATE", "SS", "EN", "RT", "SW", "BOOT", "HO", "LO"];
const P_LED: &[&str] = &["VIN", "GND", "CS", "GATE", "DIM"];
const P_CHG: &[&str] = &["VIN", "BAT", "GND", "CS", "GATE"];

pub fn pin_names(kind: &str, variant: Option<&str>) -> Option<&'static [&'static str]> {
    Some(match kind {
        "gatedrv" => match variant {
            Some("high_boot") => P_GD_HB,
            Some("half_bridge") => P_GD_HALF,
            Some("isolated") => P_GD_ISO,
            _ => P_GD_LOW,
        },
        "hbridge" => P_HB,
        "supervisor" => P_SUP,
        "pwmctl" => P_PWM,
        "ledctl" => P_LED,
        "chgctl" => P_CHG,
        "uc384x" => uc::P_UC,
        _ => return None,
    })
}

pub fn pin_counts(kind: &str, variant: Option<&str>) -> Option<&'static [usize]> {
    Some(match (kind, variant) {
        ("gatedrv", Some("isolated")) => &[4, 6],
        ("pwmctl", _) => &[9, 13],
        _ => match pin_names(kind, variant)?.len() {
            3 => &[3],
            4 => &[4],
            5 => &[5],
            6 => &[6],
            _ => &[8],
        },
    })
}

pub fn specs(kind: &str) -> Option<Vec<Spec>> {
    Some(match kind {
        "gatedrv" => vec![gt0("vdd_uvlo"), ge0("vdd_hys"), gt0("vb_uvlo"), gt0("src_a"), gt0("snk_a"), ge0("tpd"), ge0("tpd_off"), ge0("deadtime"), ge0("dt_min"), gt0("vth"), ge0("vhys"), range("interlock", 0.0, 1.0), range("boot_diode", 0.0, 1.0), gt0("r_iso"), ge0("c_iso")],
        "hbridge" => vec![gt0("rds_on"), ge0("deadtime"), gt0("ilim"), gt0("vth"), gt0("vm_uvlo")],
        "supervisor" => vec![gt0("vth"), ge0("hys"), ge0("delay"), gt0("vth_hi"), gt0("rout"), range("open_drain", 0.0, 1.0), range("active_high", 0.0, 1.0)],
        "pwmctl" => vec![
            gt0("vref"),
            gt0("fsw"),
            gt0("ea_gm"),
            gt0("ea_gain"),
            range("dmax", 0.0, 1.0),
            range("dmin", 0.0, 1.0),
            ge0("slope"),
            gt0("cs_gain"),
            gt0("cs_limit"),
            ge0("ss_time"),
            gt0("uvlo_on"),
            ge0("uvlo_off"),
            ge0("deadtime"),
            gt0("gate_drive"),
            gt0("ton"),
            ge0("blanking"),
            gt0("vramp"),
            ge0("vhys"),
            gt0("fmin"),
            gt0("fmax"),
            gt0("zcd_th"),
            gt0("vclamp"),
            ge0("toff_min"),
            gt0("t_restart"),
            range("ton_auto", 0.0, 1.0),
            ge0("dt_lo"),
            ge0("fsw_v"),
        ],
        "ledctl" => vec![gt0("vcs"), gt0("fsw"), ge0("blanking"), gt0("gate_drive"), gt0("vclamp"), range("dmax", 0.0, 1.0), gt0("uvlo_on")],
        "chgctl" => vec![gt0("ichg"), gt0("vfloat"), ge0("iterm"), ge0("precharge"), gt0("rsense"), gt0("vpre"), gt0("gate_drive")],
        "uc384x" => uc::specs(),
        _ => return None,
    })
}

pub fn check_part(p: &Part, out: &mut Vec<Diag>) {
    let allowed = match p.kind.as_str() {
        "gatedrv" => GATEDRV_VARIANTS,
        "hbridge" => HBRIDGE_VARIANTS,
        "supervisor" => SUP_VARIANTS,
        "pwmctl" => PWM_VARIANTS,
        "ledctl" => LED_VARIANTS,
        "chgctl" => CHG_VARIANTS,
        _ => return,
    };
    if let Some(v) = p.variant.as_deref() {
        if !allowed.contains(&v) {
            out.push(variant_err(p, allowed));
        }
    }
    if p.kind == "pwmctl" {
        order_check(p, "dmin", p.num("dmin", 0.0), "dmax", p.num("dmax", 0.9), out);
        order_check(p, "uvlo_off", p.num("uvlo_off", 4.0), "uvlo_on", p.num("uvlo_on", 4.5), out);
        order_check(p, "fmin", p.num("fmin", 0.5 * p.num("fsw", 2e5)), "fmax", p.num("fmax", 2.0 * p.num("fsw", 2e5)), out);
    }
}

pub fn dc_info(p: &Part) -> Option<DcInfo> {
    let n = p.pins.len();
    // every pin is tied to the ground pin through the model (pull-downs, drives, clamps)
    Some(DcInfo { groups: vec![(0..n).collect()], vbranches: vec![], ibranches: vec![], optional: vec![] })
}

pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
    match p.kind.as_str() {
        "gatedrv" => GateDrv::build(p),
        "hbridge" => Hbridge::build(p),
        "supervisor" => Supervisor::build(p),
        "pwmctl" => pwm::PwmCtl::build(p),
        "ledctl" => pwm::PwmCtl::build_led(p),
        "uc384x" => uc::Uc384x::build(p),
        _ => pwm::Chg::build(p),
    }
}

fn pidx(names: &[&str], s: &str) -> usize {
    names.iter().position(|x| *x == s).unwrap_or_else(|| panic!("no pin {s}"))
}

/// Soft clamp knee without a tail below it (see `ramp2`).
#[inline]
fn knee(x: f64, w: f64) -> (f64, f64) {
    ramp2(x, w)
}

/// Comparator with hysteresis: new state from the present one.
#[inline]
fn hyst(v: f64, th: f64, hys: f64, prev: bool) -> bool {
    if prev {
        v > th - 0.5 * hys
    } else {
        v > th + 0.5 * hys
    }
}

/// Supply current drawn smoothly (tanh at low voltage).
fn supply(g: &G2, cx: &mut LoadCtx, i0: f64) {
    let v = g.v(cx.x);
    let th = (v / 0.3).cr_tanh();
    let gg = i0 * (1.0 - th * th) / 0.3;
    g.conductance(cx, gg);
    g.current(cx, i0 * th - gg * v);
}
fn supply_i(g: &G2, x: &[f64], i0: f64) -> f64 {
    i0 * (g.v(x) / 0.3).cr_tanh()
}

/// Gate / logic output: Norton drive between two supply nodes whose weight
/// follows a smooth edge; pull-up rs, pull-down rk; high level clamped to
/// `vclamp` above the low rail.
#[derive(Clone, Debug)]
pub struct Out {
    pub pin: usize,
    pub hpin: usize,
    pub lpin: usize,
    drv: Drive,
    pub e: Edge,
    rs: f64,
    rk: f64,
    vclamp: f64,
    /// its duty and period, for the readouts (DutyMeter)
    pub duty: DutyMeter,
}

impl Out {
    pub fn new(nets: &[usize], pin: usize, hpin: usize, lpin: usize, rs: f64, rk: f64, tr: f64, vclamp: f64) -> Out {
        Out { pin, hpin, lpin, drv: Drive::new(nets[pin], nets[hpin], nets[lpin]), e: Edge::new(0.0, tr), rs, rk, vclamp, duty: DutyMeter::default() }
    }
    pub fn setup(&mut self, s: &mut Setup) {
        self.drv.setup(s);
    }
    #[inline]
    fn gw(&self, x: &[f64], t: f64) -> (f64, f64) {
        let w = self.e.value(t);
        let g = w / self.rs + (1.0 - w) / self.rk;
        let span = x[self.drv.h] - x[self.drv.l];
        let wc = if self.vclamp.is_finite() && span > self.vclamp { w * self.vclamp / span } else { w };
        (g, wc.clamp(0.0, 1.0))
    }
    pub fn load(&self, cx: &mut LoadCtx) {
        let (g, w) = self.gw(cx.x, cx.t);
        self.drv.load(cx, g, w, 0.0);
    }
    /// Add the pin currents at solution x, time t.
    pub fn currents(&self, x: &[f64], t: f64, out: &mut [f64]) {
        let (g, w) = self.gw(x, t);
        let (io, ih, il) = self.drv.currents(x, g, w, 0.0);
        out[self.pin] += io;
        out[self.hpin] += ih;
        out[self.lpin] += il;
    }
    pub fn high(&self) -> bool {
        self.e.target > 0.5
    }
    /// Switch to `on` after `delay` (no-op if already heading there).
    pub fn set(&mut self, t: f64, on: bool, delay: f64, dc: bool) -> bool {
        let v = on as u8 as f64;
        if dc {
            let ch = self.e.target != v || self.e.from != v;
            self.e = Edge { from: v, target: v, t0: -1.0, tr: self.e.tr };
            self.duty.reset(on);
            return ch;
        }
        if self.e.target == v {
            return false;
        }
        self.e.go_delayed(t, delay, v);
        self.duty.watch(&self.e, false);
        true
    }
}

/// Duty cycle and period of a switching output, for the readouts only (V1, 1.0.0: the duty next to the period on every
/// PWM output; it changes nothing the engine solves). Fed with the output's switching: an edge that turned on or off
/// counts from the start of its transition (the 50 % point of a rise and of a fall of equal length lies the same time
/// after it, so the high time at the 50 % level is fall start minus rise start). A full cycle (a rise, a fall, the next
/// rise) gives the duty (high time / period) and the period; before the first one, and once the output has stood still
/// for three periods, the duty is the present level (0 or 1) and the period 0. The same in the JS engine
/// (ui/src/engine/js/dutyMeter.ts).
#[derive(Clone, Debug)]
pub struct DutyMeter {
    on: bool,
    rise: f64,
    fall: f64,
    duty: f64,
    period: f64,
}

impl Default for DutyMeter {
    fn default() -> Self {
        DutyMeter { on: false, rise: f64::NAN, fall: f64::NAN, duty: f64::NAN, period: 0.0 }
    }
}

impl DutyMeter {
    /// The output switched to `on`, its transition starting at `t0`.
    pub fn edge(&mut self, t0: f64, on: bool) {
        if on == self.on {
            return;
        }
        self.on = on;
        if on {
            if self.rise.is_finite() && self.fall.is_finite() && self.fall > self.rise && t0 > self.fall {
                self.period = t0 - self.rise;
                self.duty = (self.fall - self.rise) / self.period;
            }
            self.rise = t0;
        } else {
            self.fall = t0;
        }
    }
    /// After an accepted step: the edge's target against the last level seen (an operating point starts over).
    pub fn watch(&mut self, e: &Edge, dc: bool) {
        let on = e.target > 0.5;
        if dc {
            self.reset(on);
        } else if on != self.on {
            self.edge(e.t0, on);
        }
    }
    /// The operating point (or a restart): no cycle seen, the present level.
    pub fn reset(&mut self, on: bool) {
        *self = DutyMeter { on, ..DutyMeter::default() };
    }
    /// (duty 0-1, period s) at time t.
    pub fn read(&self, t: f64) -> (f64, f64) {
        let last = self.rise.max(self.fall);
        if self.period > 0.0 && self.duty.is_finite() && t - last <= 3.0 * self.period {
            (self.duty, self.period)
        } else {
            (self.on as u8 as f64, 0.0)
        }
    }
    /// Push `<pin>_duty` and `<pin>_period` (the pin names of the symbol: the schematic prints the duty over that pin).
    pub fn push(&self, t: f64, keys: (&'static str, &'static str), out: &mut Vec<(&'static str, f64)>) {
        let (d, p) = self.read(t);
        out.push((keys.0, d));
        out.push((keys.1, p));
    }
}

/// 1 Mohm input pull resistor (to the ground pin or, for EN, the supply).
#[derive(Clone, Debug)]
pub struct Pull {
    pub a: usize,
    pub b: usize,
    g2: G2,
    g: f64,
}

impl Pull {
    pub fn new(a: usize, b: usize, r: f64) -> Pull {
        Pull { a, b, g2: G2::default(), g: 1.0 / r }
    }
    pub fn setup(&mut self, s: &mut Setup, nets: &[usize]) {
        self.g2 = G2::new(s, nets[self.a], nets[self.b]);
    }
    pub fn load(&self, cx: &mut LoadCtx) {
        self.g2.conductance(cx, self.g);
    }
    pub fn currents(&self, x: &[f64], out: &mut [f64]) {
        let i = self.g2.v(x) * self.g;
        out[self.a] += i;
        out[self.b] -= i;
    }
}

// ----------------------------------------------------------------- gatedrv

/// `gatedrv`: `low` (one low-side output OUT between VDD and GND),
/// `high_boot` (HO between VB and HS, bootstrap diode VDD -> VB),
/// `half_bridge` (HO from HIN, LO from LIN; optional interlock and dead
/// time: `deadtime` adds to every turn-on, `dt_min` holds a turn-on back until
/// that long after the other output's turn-off; `tpd_off` is the turn-off delay), `isolated` (6 pins IN, VDD1, GND1, OUT, GND2, VDD2 in the `high_boot`
/// order: the output side OUT between VDD2 and GND2 has its own supply, no
/// bootstrap diode, and GND2 is tied to GND1 only by the barrier `r_iso`
/// in parallel with `c_iso`; the older 4-pin form is `low` with one ground).
/// UVLO on VDD (and VB-HS) holds the outputs low. Inputs are referenced to GND with hysteresis.
pub struct GateDrv {
    nets: Vec<usize>,
    gnd: usize,
    vdd: usize,
    ins: Vec<usize>,
    pulls: Vec<Pull>,
    /// output, input index, high side
    outs: Vec<(Out, usize, bool)>,
    vbhs: Option<(usize, usize)>,
    boot: Option<Led>,
    sup: G2,
    sup_b: Option<G2>,
    lv: Vec<bool>,
    uv: bool,
    uvb: bool,
    vth: f64,
    vhys: f64,
    uv_on: f64,
    uv_off: f64,
    vb_on: f64,
    tpd: f64,
    tpd_off: f64,
    dt: f64,
    dt_min: f64,
    /// the last command of each output and when its last turn-off takes effect
    cmd: [(bool, f64); 2],
    interlock: bool,
    iq: f64,
    t_acc: f64,
    /// the isolation barrier of the 6-pin isolated form: (GND1 pin, GND2 pin, r_iso, c_iso)
    bar: Option<(usize, usize, f64, f64)>,
    bar_g: G2,
    bar_c: Cap2,
}

impl GateDrv {
    pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
        let var = p.variant.as_deref().unwrap_or("low");
        if !GATEDRV_VARIANTS.contains(&var) {
            return Err(variant_err(p, GATEDRV_VARIANTS));
        }
        let six_iso = var == "isolated" && p.nets.len() == 6;
        // the isolated driver runs on the high_boot pin roles (6 pins) or the low ones (the older 4-pin form)
        let names: &[&str] = if six_iso { P_GD_HB } else if var == "isolated" { P_GD_LOW } else { pin_names("gatedrv", Some(var)).unwrap() };
        if p.nets.len() != names.len() {
            return Err(Diag::error(codes::E_PARAM, format!("{} (gatedrv {var}) needs {} pins, has {}.", p.id, names.len(), p.nets.len()), format!("Wire {} with pins {}.", p.id, names.join(", "))).with_parts([p.id.clone()]));
        }
        let i = |s: &str| pidx(names, s);
        let (gnd, vdd) = (i("GND"), i("VDD"));
        let rs = 10.0 / p.num("src_a", 2.0);
        let rk = 10.0 / p.num("snk_a", 3.0);
        let tr = 5e-9;
        let mut outs = Vec::new();
        let mut ins = Vec::new();
        let mut vbhs = None;
        match names.len() {
            4 => {
                ins.push(i("IN"));
                outs.push((Out::new(&p.nets, i("OUT"), vdd, gnd, rs, rk, tr, f64::INFINITY), 0, false));
            }
            6 => {
                ins.push(i("IN"));
                outs.push((Out::new(&p.nets, i("HO"), i("VB"), i("HS"), rs, rk, tr, f64::INFINITY), 0, true));
                vbhs = Some((i("VB"), i("HS")));
            }
            _ => {
                ins.push(i("HIN"));
                ins.push(i("LIN"));
                outs.push((Out::new(&p.nets, i("HO"), i("VB"), i("HS"), rs, rk, tr, f64::INFINITY), 0, true));
                outs.push((Out::new(&p.nets, i("LO"), vdd, gnd, rs, rk, tr, f64::INFINITY), 1, false));
                vbhs = Some((i("VB"), i("HS")));
            }
        }
        let pulls = ins.iter().map(|&k| Pull::new(k, gnd, 1e6)).collect();
        // bootstrap diode VDD -> VB (exponential junction, ~0.8 V at 1 A)
        let boot = match vbhs {
            Some((vb, _)) if !six_iso && p.num("boot_diode", 1.0) > 0.5 => Some(Led::with_is(p.nets[vdd], p.nets[vb], 1e-9, 1.5)),
            _ => None,
        };
        let uv_on = p.num("vdd_uvlo", 4.5);
        Ok(Box::new(GateDrv {
            nets: p.nets.clone(),
            gnd,
            vdd,
            lv: vec![false; ins.len()],
            ins,
            pulls,
            outs,
            vbhs,
            boot,
            sup: G2::default(),
            sup_b: None,
            uv: false,
            uvb: false,
            vth: p.num("vth", 1.65),
            vhys: p.num("vhys", 0.8),
            uv_on,
            uv_off: uv_on - p.num("vdd_hys", 0.3),
            vb_on: p.num("vb_uvlo", 4.2),
            tpd: p.num("tpd", 20e-9),
            tpd_off: p.num("tpd_off", p.num("tpd", 20e-9)),
            dt: p.num("deadtime", 0.0),
            dt_min: p.num("dt_min", 0.0),
            cmd: [(false, f64::NEG_INFINITY); 2],
            interlock: p.num("interlock", 0.0) > 0.5,
            iq: p.num("iq", 0.1e-3),
            t_acc: 0.0,
            // datasheet class of isolated gate drivers (UCC5350, Si823x, ADuM4135): R_IO above 1e12 ohm, C_IO about 1 pF
            bar: six_iso.then(|| (gnd, i("HS"), p.num("r_iso", 1e12).max(1e-3), p.num("c_iso", 1e-12).max(0.0))),
            bar_g: G2::default(),
            bar_c: Cap2::default(),
        }))
    }
    fn v(&self, x: &[f64], a: usize, b: usize) -> f64 {
        x[self.nets[a]] - x[self.nets[b]]
    }
    fn read(&self, x: &[f64]) -> (Vec<bool>, bool, bool) {
        let lv = self.ins.iter().zip(&self.lv).map(|(&k, &pr)| hyst(self.v(x, k, self.gnd), self.vth, self.vhys, pr)).collect();
        let vd = self.v(x, self.vdd, self.gnd);
        let uv = if self.uv { vd > self.uv_off } else { vd > self.uv_on };
        let uvb = match self.vbhs {
            Some((vb, hs)) => {
                let v = self.v(x, vb, hs);
                if self.uvb {
                    v > self.vb_on - 0.3
                } else {
                    v > self.vb_on
                }
            }
            None => true,
        };
        (lv, uv, uvb)
    }
}

impl Device for GateDrv {
    fn setup(&mut self, s: &mut Setup) {
        for o in self.outs.iter_mut() {
            o.0.setup(s);
        }
        for p in self.pulls.iter_mut() {
            p.setup(s, &self.nets);
        }
        if let Some(b) = self.boot.as_mut() {
            b.setup(s);
        }
        self.sup = G2::new(s, self.nets[self.vdd], self.nets[self.gnd]);
        if let Some((vb, hs)) = self.vbhs {
            self.sup_b = Some(G2::new(s, self.nets[vb], self.nets[hs]));
        }
        if let Some((a, b, _, c)) = self.bar {
            self.bar_g = G2::new(s, self.nets[a], self.nets[b]);
            if c > 0.0 {
                self.bar_c = Cap2::new(s, self.nets[a], self.nets[b]);
            }
        }
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        for o in &self.outs {
            o.0.load(cx);
        }
        for p in &self.pulls {
            p.load(cx);
        }
        if let Some(b) = self.boot.as_mut() {
            b.load(cx);
        }
        supply(&self.sup, cx, self.iq);
        if let Some(g) = &self.sup_b {
            supply(g, cx, 0.5 * self.iq);
        }
        if let Some((_, _, r, c)) = self.bar {
            self.bar_g.conductance(cx, 1.0 / r);
            if c > 0.0 {
                self.bar_c.load(cx, c);
            }
        }
    }
    fn converged(&self, x: &[f64]) -> bool {
        self.boot.as_ref().is_none_or(|b| b.converged(x))
    }
    fn event(&self, a: &AcceptCtx) -> bool {
        if a.dc {
            return false;
        }
        let (lv, uv, uvb) = self.read(a.x);
        lv != self.lv || uv != self.uv || uvb != self.uvb
    }
    fn accept(&mut self, a: &AcceptCtx) -> bool {
        self.t_acc = a.t;
        let (lv, uv, uvb) = self.read(a.x);
        let changed = lv != self.lv || uv != self.uv || uvb != self.uvb;
        if !changed && !a.dc {
            return false;
        }
        self.lv = lv;
        self.uv = uv;
        self.uvb = uvb;
        let both = self.lv.len() == 2 && self.lv[0] && self.lv[1];
        let mut ch = false;
        let mut on = [false; 2];
        for (j, (_, k, high)) in self.outs.iter().enumerate() {
            on[j] = self.lv[*k] && self.uv && (!*high || self.uvb) && !(self.interlock && both);
            if !on[j] && self.cmd[j].0 && !a.dc {
                self.cmd[j].1 = a.t + self.tpd_off;
            }
            self.cmd[j].0 = on[j];
        }
        for (j, (o, _, _)) in self.outs.iter_mut().enumerate() {
            let delay = if on[j] { (self.tpd + self.dt).max(self.cmd[1 - j].1 + self.dt_min - a.t) } else { self.tpd_off };
            ch |= o.set(a.t, on[j], delay, a.dc);
        }
        ch || a.dc && changed
    }
    fn has_breakpoints(&self) -> bool {
        true
    }
    fn next_breakpoint(&self, t: f64) -> f64 {
        self.outs.iter().map(|o| o.0.e.next_breakpoint(t)).fold(f64::INFINITY, f64::min)
    }
    fn pin_currents(&self, x: &[f64], st: &States, out: &mut [f64]) {
        for v in out.iter_mut() {
            *v = 0.0;
        }
        for o in &self.outs {
            o.0.currents(x, self.t_acc, out);
        }
        for p in &self.pulls {
            p.currents(x, out);
        }
        if let Some((a, b, r, c)) = self.bar {
            let i = self.bar_g.v(x) / r + if c > 0.0 { self.bar_c.current(st) } else { 0.0 };
            out[a] += i;
            out[b] -= i;
        }
        if let (Some(b), Some((vb, _))) = (&self.boot, self.vbhs) {
            let i = b.current(x);
            out[self.vdd] += i;
            out[vb] -= i;
        }
        let iq = supply_i(&self.sup, x, self.iq);
        out[self.vdd] += iq;
        out[self.gnd] -= iq;
        if let (Some(g), Some((vb, hs))) = (&self.sup_b, self.vbhs) {
            let i = supply_i(g, x, 0.5 * self.iq);
            out[vb] += i;
            out[hs] -= i;
        }
    }
    fn readouts(&self, _x: &[f64], out: &mut Vec<(&'static str, f64)>) {
        const N: [&str; 2] = ["out1", "out2"];
        for (k, o) in self.outs.iter().enumerate() {
            out.push((N[k], o.0.e.value(self.t_acc)));
        }
        out.push(("uvlo_ok", (self.uv && self.uvb) as u8 as f64));
        // the duty and period of each output, under its symbol pin's name (OUT; HO on high_boot; HO and LO on half_bridge;
        // OUT on the isolated driver, which runs on the high_boot roles)
        let keys: &[(&'static str, &'static str)] = if self.outs.len() == 2 {
            &[("HO_duty", "HO_period"), ("LO_duty", "LO_period")]
        } else if self.outs[0].2 && self.bar.is_none() {
            &[("HO_duty", "HO_period")]
        } else {
            &[("OUT_duty", "OUT_period")]
        };
        for (o, k) in self.outs.iter().zip(keys) {
            o.0.duty.push(self.t_acc, *k, out);
        }
    }
    fn digital(&self, out: &mut Vec<DigitalValue>) {
        let names: &[&str] = if self.outs.len() == 2 { &["ho", "lo"] } else if self.outs[0].2 { &["ho"] } else { &["out"] };
        for (o, n) in self.outs.iter().zip(names) {
            out.push(DigitalValue::bit(n, o.0.high()));
        }
    }
}

// ----------------------------------------------------------------- hbridge

/// `hbridge` (single full bridge, DRV8871 / DRV8838 style): `in1_in2`
/// (IN1/IN2: 10 forward, 01 reverse, 11 brake low, 00 coast) and `pwm_dir`
/// (IN1 = PWM/EN, IN2 = DIR / PHASE; EN low brakes low). Legs are switches
/// of rds_on with body diodes; break-before-make by `deadtime`; the
/// current limit chops (opens the driving high side) when a leg sources
/// more than ilim, re-enabled after 25 us (DRV8871 tOFF).
pub struct Hbridge {
    nets: Vec<usize>,
    legs: [(usize, Contact, Contact, Led, Led); 2],
    pulls: [Pull; 2],
    sup: G2,
    pwm_dir: bool,
    lv: [bool; 2],
    uv: bool,
    vth: f64,
    vm_uvlo: f64,
    dt: f64,
    ilim: f64,
    chop_until: f64,
    t_acc: f64,
    /// OUT1 / OUT2 driven high (the high side closed), for the readouts
    duty: [DutyMeter; 2],
}

const HB_VM: usize = 0;
const HB_GND: usize = 1;

impl Hbridge {
    pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
        let var = p.variant.as_deref().unwrap_or("in1_in2");
        if !HBRIDGE_VARIANTS.contains(&var) {
            return Err(variant_err(p, HBRIDGE_VARIANTS));
        }
        let n = &p.nets;
        let ron = p.num("rds_on", 0.5);
        let leg = |o: usize| (o, Contact::new(n[o], n[HB_VM], ron, 1e8, 50e-9, false), Contact::new(n[o], n[HB_GND], ron, 1e8, 50e-9, false), Led::with_is(n[o], n[HB_VM], 1e-12, 1.3), Led::with_is(n[HB_GND], n[o], 1e-12, 1.3));
        Ok(Box::new(Hbridge {
            nets: n.clone(),
            legs: [leg(4), leg(5)],
            pulls: [Pull::new(2, HB_GND, 1e5), Pull::new(3, HB_GND, 1e5)],
            sup: G2::default(),
            pwm_dir: var == "pwm_dir",
            lv: [false; 2],
            uv: false,
            vth: p.num("vth", 1.5),
            vm_uvlo: p.num("vm_uvlo", 4.0),
            dt: p.num("deadtime", 200e-9),
            ilim: p.num("ilim", 3.6),
            chop_until: -1.0,
            t_acc: 0.0,
            duty: [DutyMeter::default(), DutyMeter::default()],
        }))
    }
    fn read(&self, x: &[f64]) -> ([bool; 2], bool) {
        let g = x[self.nets[HB_GND]];
        let l = [hyst(x[self.nets[2]] - g, self.vth, 0.2, self.lv[0]), hyst(x[self.nets[3]] - g, self.vth, 0.2, self.lv[1])];
        let vm = x[self.nets[HB_VM]] - g;
        (l, if self.uv { vm > self.vm_uvlo - 0.2 } else { vm > self.vm_uvlo })
    }
    /// (high on, low on) per leg.
    fn states(&self, t: f64) -> [(bool, bool); 2] {
        if !self.uv {
            return [(false, false); 2];
        }
        let [a, b] = self.lv;
        let mut s = if self.pwm_dir {
            match (a, b) {
                (false, _) => [(false, true), (false, true)],
                (true, true) => [(true, false), (false, true)],
                (true, false) => [(false, true), (true, false)],
            }
        } else {
            match (a, b) {
                (false, false) => [(false, false), (false, false)],
                (true, false) => [(true, false), (false, true)],
                (false, true) => [(false, true), (true, false)],
                (true, true) => [(false, true), (false, true)],
            }
        };
        if t < self.chop_until {
            // current chopping: the high side opens, the low sides recirculate (slow decay)
            for leg in s.iter_mut() {
                if leg.0 {
                    *leg = (false, true);
                }
            }
        }
        s
    }
    fn apply(&mut self, t: f64, dc: bool) -> bool {
        let st = self.states(t);
        let dt = self.dt;
        let mut ch = false;
        for ((leg, (on_h, on_l)), m) in self.legs.iter_mut().zip(st).zip(self.duty.iter_mut()) {
            // the output is driven high from the high side's closing (after the dead time) to its opening
            if dc {
                m.reset(on_h);
            } else if leg.1.closed() != on_h {
                m.edge(if on_h { t + dt } else { t }, on_h);
            }
            for (c, on) in [(&mut leg.1, on_h), (&mut leg.2, on_l)] {
                if dc {
                    ch |= c.closed() != on;
                    c.set_now(on);
                } else if c.closed() != on {
                    c.go(if on { t + dt } else { t }, on, 0.0);
                    ch = true;
                }
            }
        }
        ch
    }
    fn src_current(&self, x: &[f64]) -> f64 {
        // largest current leaving VM through a closed high side
        self.legs.iter().map(|l| -l.1.current(x)).fold(0.0, f64::max)
    }
}

impl Device for Hbridge {
    fn setup(&mut self, s: &mut Setup) {
        for l in self.legs.iter_mut() {
            l.1.setup(s);
            l.2.setup(s);
            l.3.setup(s);
            l.4.setup(s);
        }
        for p in self.pulls.iter_mut() {
            p.setup(s, &self.nets);
        }
        self.sup = G2::new(s, self.nets[HB_VM], self.nets[HB_GND]);
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        for l in self.legs.iter_mut() {
            l.1.load(cx);
            l.2.load(cx);
            l.3.load(cx);
            l.4.load(cx);
        }
        for p in &self.pulls {
            p.load(cx);
        }
        supply(&self.sup, cx, 1e-3);
    }
    fn converged(&self, x: &[f64]) -> bool {
        self.legs.iter().all(|l| l.3.converged(x) && l.4.converged(x))
    }
    fn event(&self, a: &AcceptCtx) -> bool {
        if a.dc {
            return false;
        }
        let (l, uv) = self.read(a.x);
        l != self.lv || uv != self.uv || (a.t >= self.chop_until && self.src_current(a.x) > self.ilim * 1.02)
    }
    fn accept(&mut self, a: &AcceptCtx) -> bool {
        self.t_acc = a.t;
        let (l, uv) = self.read(a.x);
        let mut ch = false;
        if l != self.lv || uv != self.uv || a.dc {
            self.lv = l;
            self.uv = uv;
            ch |= self.apply(a.t, a.dc);
        }
        if !a.dc && a.t >= self.chop_until && self.src_current(a.x) > self.ilim {
            self.chop_until = a.t + 25e-6;
            ch |= self.apply(a.t, false);
        } else if !a.dc && self.chop_until > 0.0 && a.t >= self.chop_until {
            self.chop_until = -1.0;
            ch |= self.apply(a.t, false);
        }
        for l in self.legs.iter_mut() {
            ch |= l.1.accept(a.t);
            ch |= l.2.accept(a.t);
        }
        ch
    }
    fn has_breakpoints(&self) -> bool {
        true
    }
    fn next_breakpoint(&self, t: f64) -> f64 {
        let c = if self.chop_until > t { self.chop_until } else { f64::INFINITY };
        self.legs.iter().map(|l| l.1.next_breakpoint(t).min(l.2.next_breakpoint(t))).fold(c, f64::min)
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        for v in out.iter_mut() {
            *v = 0.0;
        }
        for l in &self.legs {
            let ih = l.1.current(x) + l.3.current(x);
            let il = l.2.current(x) - l.4.current(x);
            out[l.0] += ih + il;
            out[HB_VM] -= ih;
            out[HB_GND] -= il;
        }
        for p in &self.pulls {
            p.currents(x, out);
        }
        let iq = supply_i(&self.sup, x, 1e-3);
        out[HB_VM] += iq;
        out[HB_GND] -= iq;
    }
    fn readouts(&self, x: &[f64], out: &mut Vec<(&'static str, f64)>) {
        let l = &self.legs[0];
        out.push(("i_load", -(l.1.current(x) + l.3.current(x) + l.2.current(x) - l.4.current(x))));
        self.duty[0].push(self.t_acc, ("OUT1_duty", "OUT1_period"), out);
        self.duty[1].push(self.t_acc, ("OUT2_duty", "OUT2_period"), out);
    }
    fn digital(&self, out: &mut Vec<DigitalValue>) {
        out.push(DigitalValue::bit("in1", self.lv[0]));
        out.push(DigitalValue::bit("in2", self.lv[1]));
    }
}

// -------------------------------------------------------------- supervisor

/// `supervisor`: `reset` (active-low RESET: high `delay` after VIN rises
/// above vth + hys, low at once below vth), `uvlo` (high above vth + hys,
/// low below vth, no delay), `window` (high while vth < VIN < vth_hi).
/// Push-pull from VIN behind rout, or open drain (`open_drain` = 1).
/// `active_high` inverts the output.
pub struct Supervisor {
    nets: Vec<usize>,
    kind: u8,
    out: Out,
    ok: bool,
    vth: f64,
    hys: f64,
    vhi: f64,
    delay: f64,
    inv: bool,
    t_ok: f64,
    t_acc: f64,
    sup: G2,
}

impl Supervisor {
    pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
        let var = p.variant.as_deref().unwrap_or("reset");
        if !SUP_VARIANTS.contains(&var) {
            return Err(variant_err(p, SUP_VARIANTS));
        }
        let kind = SUP_VARIANTS.iter().position(|v| *v == var).unwrap() as u8;
        let vth = p.num("vth", 2.93);
        let rout = p.num("rout", 100.0);
        let od = p.num("open_drain", 0.0) > 0.5;
        Ok(Box::new(Supervisor {
            nets: p.nets.clone(),
            kind,
            out: Out::new(&p.nets, 2, 0, 1, if od { 1e9 } else { rout }, rout, 20e-9, f64::INFINITY),
            ok: false,
            vth,
            hys: p.num("hys", 0.01 * vth),
            vhi: p.num("vth_hi", 1.1 * vth),
            delay: p.num("delay", if var == "reset" { 0.2e-3 } else { 0.0 }),
            inv: p.num("active_high", 0.0) > 0.5,
            t_ok: f64::INFINITY,
            t_acc: 0.0,
            sup: G2::default(),
        }))
    }
    fn good(&self, x: &[f64]) -> bool {
        let v = x[self.nets[0]] - x[self.nets[1]];
        let lo = hyst(v, self.vth + 0.5 * self.hys, self.hys, self.ok);
        if self.kind == 2 {
            lo && !hyst(v, self.vhi - 0.5 * self.hys, self.hys, !self.ok)
        } else {
            lo
        }
    }
}

impl Device for Supervisor {
    fn setup(&mut self, s: &mut Setup) {
        self.out.setup(s);
        self.sup = G2::new(s, self.nets[0], self.nets[1]);
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        self.out.load(cx);
        supply(&self.sup, cx, 5e-6);
    }
    fn event(&self, a: &AcceptCtx) -> bool {
        !a.dc && self.good(a.x) != self.ok
    }
    fn save(&self) -> Vec<f64> {
        // a topology edit must not pulse RESET (the supply has been good all along)
        let mut v = vec![self.ok as u8 as f64, self.t_ok];
        self.out.e.save_into(&mut v);
        v
    }
    fn restore(&mut self, s: &[f64]) {
        if s.len() >= 5 {
            self.ok = s[0] != 0.0;
            self.t_ok = s[1];
            self.out.e = self.out.e.restored(s, 2);
        }
    }
    fn accept(&mut self, a: &AcceptCtx) -> bool {
        self.t_acc = a.t;
        let g = self.good(a.x);
        let mut ch = false;
        if g != self.ok || a.dc {
            self.ok = g;
            // at the operating point the supply has been up for longer than the delay
            self.t_ok = if g { if a.dc { a.t } else { a.t + self.delay } } else { f64::INFINITY };
        }
        let high = (self.ok && a.t >= self.t_ok - 1e-15) != self.inv;
        ch |= self.out.set(a.t, high, 0.0, a.dc);
        ch
    }
    fn has_breakpoints(&self) -> bool {
        true
    }
    fn next_breakpoint(&self, t: f64) -> f64 {
        let b = if self.t_ok.is_finite() && self.t_ok > t { self.t_ok } else { f64::INFINITY };
        b.min(self.out.e.next_breakpoint(t))
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        for v in out.iter_mut() {
            *v = 0.0;
        }
        self.out.currents(x, self.t_acc, out);
        let i = supply_i(&self.sup, x, 5e-6);
        out[0] += i;
        out[1] -= i;
    }
    fn digital(&self, out: &mut Vec<DigitalValue>) {
        out.push(DigitalValue::bit("out", self.out.high()));
    }
    fn readouts(&self, _x: &[f64], out: &mut Vec<(&'static str, f64)>) {
        out.push(("ok", self.ok as u8 as f64));
    }
}

#[path = "ctrl_pwm.rs"]
pub mod pwm;
#[path = "ctrl_uc.rs"]
pub mod uc;

#[cfg(test)]
mod duty_meter_tests {
    use super::DutyMeter;

    /// V1: a cycle counts at its closing rise; before the first one and after three still periods the level; the
    /// operating point starts over (the same cases as ui/tests/duty-meter.test.mjs for the JS twin).
    #[test]
    fn the_duty_meter_reads_the_last_full_cycle() {
        let mut m = DutyMeter::default();
        m.reset(false);
        assert_eq!(m.read(0.0), (0.0, 0.0));
        m.edge(1e-6, true);
        assert_eq!(m.read(1.5e-6), (1.0, 0.0));
        m.edge(4e-6, false);
        m.edge(11e-6, true);
        let (d, p) = m.read(12e-6);
        assert!((d - 0.3).abs() < 1e-12 && (p - 1e-5).abs() < 1e-18, "{d} {p}");
        assert!((m.read(11e-6 + 2.9e-5).0 - 0.3).abs() < 1e-12);
        assert_eq!(m.read(11e-6 + 3.1e-5), (1.0, 0.0));
        m.reset(true);
        assert_eq!(m.read(1.0), (1.0, 0.0));
    }
}
