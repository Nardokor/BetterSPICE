//! `hsctl`: power-path controllers that drive an external N-channel FET — hot-swap / in-rush controllers and
//! ideal-diode (ORing) controllers.
//!
//! The `loadsw` block is an integrated pass switch (its power path is inside the part); a hot-swap controller
//! (`GATE`, `SENSE`, `OUT`, `TIMER`, `PGD`, `EN`/`UVLO`, `FB`, `OVLO`, `PWR`) or an ORing controller (`GATE`, `IN`,
//! `OUT`, `VS`, `OFF`, `nFGD`) is the opposite: the controller drives the gate of a MOSFET that is in the user's
//! circuit and watches the voltage across the shunt or the FET. This block is that controller; the FET stays outside
//! and is not modelled by it.
//!
//! One 11-pin list, the same for both variants:
//! `VIN, GND, GATE, SENSE, OUT, EN, TIMER, PGD, FB, OVLO, PWR`.
//!
//! - `hotswap`: `VIN`/`GND` are the supply, `SENSE` the current-sense input (`VIN - SENSE` is the shunt voltage),
//!   `OUT` the FET source (the output rail). `EN` is the EN/UVLO input (on above `v_en`), `OVLO` the over-voltage
//!   input (off above `v_ovlo`), `FB` the output-voltage feedback for `PGD`, `TIMER` the capacitor node of the fault
//!   timer, `PGD` the open-drain power-good output (`pgd_low` = 1 for an active-low `nPGD`), `PWR` unused (the power
//!   limit is not modelled; the bench keeps the FET power below it). The gate is driven by a current source `ig_on`
//!   from `VIN` into `GATE`, clamped at `V(OUT) + vg_max`; a current-limit amplifier sinks `k_cl` A/V of over-drive
//!   above `vcl` on the shunt, holding the current at `vcl / R_sense`; when the controller is off or in fault the
//!   gate is pulled down with `ig_off` (a current sink; `r_off` is the resistance near zero) and `ig_flt` in a
//!   fault. The fault timer charges a capacitor on `TIMER` at `it_chg` while `timer_src` says so (0 = current
//!   limit, 1 = FET `V(SENSE) > V(OUT)` for a VDS comparator) and discharges it at `it_dis` otherwise;
//!   `TIMER > v_timer` turns the gate off; `retry` = 1 restarts once `TIMER < v_timer_rst`, `retry` = 0 keeps it
//!   off until `EN` is released.
//! - `ideal_diode`: `VIN` is the `VS` supply, `SENSE` is the anode (`IN`), `OUT` the cathode; `EN` is the `OFF`
//!   input (off above `v_en`). The gate is driven by `ig_on` from `SENSE` into `GATE`, clamped at
//!   `V(SENSE) + vg_max`; a forward-drop loop sinks `k_fb * (v_fwd - (V(SENSE) - V(OUT)))` (up to `i_fb_max`) from
//!   `GATE` to `SENSE`, so the forward drop settles at `v_fwd - ig_on / k_fb` (the part's minimum-VDS clamp); when
//!   `V(OUT) - V(SENSE) > v_rev` the gate is pulled to `SENSE` through `r_off` and the FET blocks the reverse
//!   current. With `v_fgd > 0` the `PGD` pin is the forward-drop flag: open drain low while
//!   `V(SENSE) - V(OUT) > v_fgd` (`nFGD`).
//!
//! The block has the usual discrete state (enable / over-voltage / reverse / PGD / fault) changed only in `accept`;
//! `event` reports a crossing so the engine lands the step on it. Supply current `iq` (enabled) / `iq_off` (off) is
//! drawn from `VIN`; `i_sense` is a bias current sunk from the `SENSE` pin (an external resistor to `VIN` then sets
//! a VDS threshold, as the LM5060 does).

use super::common::*;
use crate::checks::DcInfo;
use crate::circuit::Part;
use crate::device::Device;
use crate::diag::Diag;
use crate::engine::{AcceptCtx, LoadCtx, Setup, States};
use crate::math::CrMath as _;
use crate::num::{sigmoid, smax};

/// Smooth positive part: exactly zero at and below zero, `x` well above, a soft corner of width `w` at the origin
/// (a plain smooth max keeps a `w/2` tail that pulled the current-driven gate and the timer capacitor negative).
#[inline]
fn spos(x: f64, w: f64) -> f64 {
    if x <= 0.0 {
        0.0
    } else {
        x * sigmoid(x / w)
    }
}

pub const HSCTL_VARIANTS: &[&str] = &["hotswap", "ideal_diode"];

/// Engine pin order of the 11-pin list.
pub const P_HS: &[&str] = &["VIN", "GND", "GATE", "SENSE", "OUT", "EN", "TIMER", "PGD", "FB", "OVLO", "PWR"];

const VIN: usize = 0;
const GND: usize = 1;
const GATE: usize = 2;
const SENSE: usize = 3;
const OUT: usize = 4;
const EN: usize = 5;
const TIMER: usize = 6;
const PGD: usize = 7;
const FB: usize = 8;
const OVLO: usize = 9;

pub fn pin_names(kind: &str, _variant: Option<&str>) -> Option<&'static [&'static str]> {
    match kind {
        "hsctl" => Some(P_HS),
        _ => None,
    }
}

pub fn pin_counts(kind: &str, _variant: Option<&str>) -> Option<&'static [usize]> {
    match kind {
        "hsctl" => Some(&[11]),
        _ => None,
    }
}

pub fn specs(kind: &str) -> Option<Vec<Spec>> {
    Some(match kind {
        "hsctl" => vec![
            gt0("ig_on"), ge0("ig_off"), gt0("r_off"), ge0("vg_max"), ge0("vcl"), ge0("k_cl"), ge0("iq"), ge0("iq_off"),
            ge0("v_en"), ge0("v_en_hys"), ge0("v_ovlo"), ge0("v_por"), ge0("v_rev"), ge0("v_rev_hys"), ge0("v_fwd"), gt0("k_fb"),
            ge0("i_fb_max"), ge0("v_pgd"), ge0("v_fgd"), ge0("v_fgd_hys"), ge0("it_chg"), ge0("it_norm"), ge0("it_dis"),
            ge0("v_timer"), ge0("v_timer_rst"), ge0("i_sense"), ge0("ig_flt"), ge0("r_pgd_on"), ge0("r_pgd_off"),
            range("pgd_src", 0.0, 2.0), range("pgd_low", 0.0, 1.0), range("retry", 0.0, 1.0), range("timer_src", 0.0, 2.0),
        ],
        _ => return None,
    })
}

pub fn check_part(p: &Part, out: &mut Vec<Diag>) {
    if let Some(v) = p.variant.as_deref() {
        if !HSCTL_VARIANTS.contains(&v) {
            out.push(variant_err(p, HSCTL_VARIANTS));
        }
    }
}

pub fn dc_info(p: &Part) -> Option<DcInfo> {
    let names = pin_names(&p.kind, p.variant.as_deref())?;
    let n = p.pins.len().min(names.len());
    // an open-drain output has no DC path of its own; every other pin is part of the controller's one group
    let optional: Vec<usize> = (0..n).filter(|&k| names[k] == "PGD").collect();
    let groups = vec![(0..n).filter(|k| !optional.contains(k)).collect()];
    Some(DcInfo { groups, vbranches: vec![], ibranches: vec![], optional })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Var {
    Hotswap,
    Ideal,
}

#[derive(Clone, Debug)]
struct Params {
    ig_on: f64,
    ig_off: f64,
    ig_flt: f64,
    r_off: f64,
    vg_max: f64,
    vcl: f64,
    k_cl: f64,
    iq: f64,
    iq_off: f64,
    v_en: f64,
    v_en_hys: f64,
    v_ovlo: f64,
    v_por: f64,
    v_rev: f64,
    v_rev_hys: f64,
    v_fwd: f64,
    k_fb: f64,
    i_fb_max: f64,
    v_pgd: f64,
    v_fgd: f64,
    v_fgd_hys: f64,
    it_chg: f64,
    it_norm: f64,
    it_dis: f64,
    v_timer: f64,
    v_timer_rst: f64,
    i_sense: f64,
    r_pgd_on: f64,
    r_pgd_off: f64,
    pgd_src: u8,
    pgd_low: bool,
    retry: bool,
    timer_src: u8,
}

/// The discrete state the block holds between accepted points.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct St {
    /// hot-swap: enabled (EN above the threshold, no over-voltage, supply up); ideal: OFF released, supply up
    run: bool,
    /// ideal: reverse current detected (gate pulled off)
    rev: bool,
    /// hot-swap: fault latch (timer expired)
    fault: bool,
    /// PGD pull-down closed (hot-swap: pull-down; ideal: forward-drop flag pull-down)
    pgd: bool,
    /// hot-swap: timer source condition is true (in current limit / VDS fault)
    src: bool,
}

pub struct HsCtl {
    var: Var,
    p: Params,
    n: [usize; 11],
    fd: FdLim,
    st: St,
}

impl HsCtl {
    pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
        let var = match p.variant.as_deref() {
            Some("ideal_diode") => Var::Ideal,
            Some("hotswap") | None => Var::Hotswap,
            Some(_) => return Err(variant_err(p, HSCTL_VARIANTS)),
        };
        if p.nets.len() != P_HS.len() {
            return Err(Diag::error(
                crate::diag::codes::E_PARAM,
                format!("{} (hsctl) needs {} pins, has {}.", p.id, P_HS.len(), p.nets.len()),
                format!("Wire {} with pins {}.", p.id, P_HS.join(", ")),
            )
            .with_parts([p.id.clone()]));
        }
        let hot = var == Var::Hotswap;
        let q = Params {
            ig_on: p.num("ig_on", if hot { 20e-6 } else { 32e-6 }),
            ig_off: p.num("ig_off", if hot { 2e-3 } else { 1.0 }),
            ig_flt: p.num("ig_flt", if hot { 80e-3 } else { 1.0 }),
            r_off: p.num("r_off", if hot { 1.0 } else { 1.5 }),
            vg_max: p.num("vg_max", if hot { 12.0 } else { 18.0 }),
            vcl: p.num("vcl", 0.0),
            k_cl: p.num("k_cl", if hot { 0.05 } else { 0.0 }).max(1e-9),
            iq: p.num("iq", if hot { 1e-3 } else { 100e-6 }),
            iq_off: p.num("iq_off", 0.0),
            v_en: p.num("v_en", if hot { 1.2 } else { 1.47 }),
            v_en_hys: p.num("v_en_hys", if hot { 0.1 } else { 0.16 }),
            v_ovlo: p.num("v_ovlo", 0.0),
            v_por: p.num("v_por", 0.0),
            v_rev: p.num("v_rev", 0.027),
            v_rev_hys: p.num("v_rev_hys", 0.010),
            v_fwd: p.num("v_fwd", 0.020),
            k_fb: p.num("k_fb", 0.050).max(1e-9),
            i_fb_max: p.num("i_fb_max", 50e-6),
            v_pgd: p.num("v_pgd", 0.0),
            v_fgd: p.num("v_fgd", 0.0),
            v_fgd_hys: p.num("v_fgd_hys", 0.095),
            it_chg: p.num("it_chg", 0.0),
            it_norm: p.num("it_norm", 0.0),
            it_dis: p.num("it_dis", 6e-3),
            v_timer: p.num("v_timer", 2.0),
            v_timer_rst: p.num("v_timer_rst", 0.3),
            i_sense: p.num("i_sense", 0.0),
            r_pgd_on: p.num("r_pgd_on", 7.5).max(1e-3),
            r_pgd_off: p.num("r_pgd_off", 100e6).max(1.0),
            pgd_src: p.num("pgd_src", 0.0).round().clamp(0.0, 2.0) as u8,
            pgd_low: p.num("pgd_low", 0.0) >= 0.5,
            retry: p.num("retry", 0.0) >= 0.5,
            timer_src: p.num("timer_src", 0.0).round().clamp(0.0, 2.0) as u8,
        };
        Ok(Box::new(HsCtl { var, p: q, n: [p.nets[0], p.nets[1], p.nets[2], p.nets[3], p.nets[4], p.nets[5], p.nets[6], p.nets[7], p.nets[8], p.nets[9], p.nets[10]], fd: FdLim::default(), st: St::default() }))
    }

    /// The state the circuit asks for at solution `x` (hysteresis from `self.st`).
    fn next_state(&self, x: &[f64]) -> St {
        let st = self.st;
        let v = |k: usize| x[self.n[k]] - x[self.n[GND]];
        let por = self.p.v_por <= 0.0 || if st.run { v(VIN) > 0.9 * self.p.v_por } else { v(VIN) > self.p.v_por };
        let mut o = St { run: false, rev: false, fault: false, pgd: false, src: false };
        match self.var {
            Var::Hotswap => {
                let en = if st.run { v(EN) > self.p.v_en - self.p.v_en_hys } else { v(EN) > self.p.v_en };
                let ov = self.p.v_ovlo > 0.0 && v(OVLO) > self.p.v_ovlo;
                o.run = en && !ov && por;
                let vsense = v(VIN) - v(SENSE);
                let vds = v(SENSE) - v(OUT);
                o.src = match self.p.timer_src {
                    0 => self.p.vcl > 0.0 && vsense > self.p.vcl,
                    1 => vds > 0.0,
                    _ => false,
                };
                o.fault = if st.fault {
                    if self.p.retry {
                        v(TIMER) > self.p.v_timer_rst
                    } else {
                        o.run
                    }
                } else {
                    o.run && o.src && self.p.it_chg > 0.0 && v(TIMER) > self.p.v_timer
                };
                let good = o.run && !o.fault && match self.p.pgd_src {
                    0 => v(FB) > self.p.v_pgd,
                    1 => vds < self.p.v_pgd,
                    _ => true,
                };
                o.pgd = if self.p.pgd_src == 2 { false } else if self.p.pgd_low { good } else { !good };
            }
            Var::Ideal => {
                let off = if st.run { v(EN) > self.p.v_en } else { v(EN) > self.p.v_en - self.p.v_en_hys };
                o.run = !off && por;
                let drev = v(OUT) - v(SENSE);
                o.rev = if st.rev { drev > self.p.v_rev - self.p.v_rev_hys } else { drev > self.p.v_rev };
                if self.p.v_fgd > 0.0 {
                    // the forward-drop flag is a FET test: low only while the controller is OFF and the body diode
                    // carries the current (its own drop above `v_fgd`)
                    let drop = v(SENSE) - v(OUT);
                    let th = if st.pgd { self.p.v_fgd - self.p.v_fgd_hys } else { self.p.v_fgd };
                    o.pgd = !o.run && drop > th;
                }
            }
        }
        o
    }

    /// Pin currents (leaving each pin into the block) at pin voltages `v` (indexed by [`P_HS`] order) and state `st`.
    fn currents(var: Var, p: &Params, v: &[f64], st: St, i: &mut [f64]) {
        for q in i.iter_mut() {
            *q = 0.0;
        }
        let r = |k: usize| v[k] - v[GND];
        let sup = r(VIN).max(r(SENSE)).max(r(OUT));
        let up = (sup / 0.3).cr_tanh();
        let isup = (if st.run { p.iq } else { p.iq_off }) * up;
        i[VIN] += isup;
        i[GND] -= isup;
        match var {
            Var::Hotswap => {
                let vg = r(GATE);
                let vout = r(OUT);
                let vsense = r(VIN) - r(SENSE);
                // a 100 MOhm bleed from gate to source: a DC path for the gate node with the FET and its gate capacitor
                // in the circuit (the operating point is otherwise singular at the gate before the ramp starts), and
                // 0.17 uA at the 16.8 V clamp, negligible next to the 20-24 uA gate current
                let bleed = (vg - vout) / 1e8;
                i[GATE] += bleed;
                i[OUT] -= bleed;
                if st.run && !st.fault {
                    let src = p.ig_on * up;
                    i[GND] += src;
                    i[GATE] -= src;
                    // gate clamp above OUT
                    let cl = 0.5 * spos(vg - (vout + p.vg_max), 0.01);
                    i[GATE] += cl;
                    i[OUT] -= cl;
                    // current-limit amplifier
                    if p.vcl > 0.0 {
                        let cli = p.k_cl * spos(vsense - p.vcl, 0.0005);
                        i[GATE] += cli;
                        i[GND] -= cli;
                    }
                } else {
                    // off or fault: a current sink to ground, resistive near zero (ig_off down to r_off * ig_off);
                    // the smooth max without the shift turns into a small source below zero, which clamps the gate
                    // at ground and gives the gate node a DC path in the operating point
                    let isink = if st.fault { p.ig_flt } else { p.ig_off };
                    let g = isink * ((smax(vg, 0.0, 0.002) - 0.001) / (p.r_off * isink.max(1e-12))).cr_tanh();
                    i[GATE] += g;
                    i[GND] -= g;
                }
                if p.i_sense > 0.0 {
                    i[SENSE] += p.i_sense;
                    i[GND] -= p.i_sense;
                }
                // gate low clamp (the part's gate-to-ground diode): the gate cannot go below -0.1 V, so the gate
                // coupling capacitor does not carry the gate negative while the output collapses
                let lo = 0.5 * spos(-0.1 - vg, 0.01);
                i[GATE] -= lo;
                i[GND] += lo;
                let ic = if st.run && !st.fault { if st.src { p.it_chg } else { p.it_norm } } else { 0.0 };
                if ic > 0.0 {
                    i[GND] += ic;
                    i[TIMER] -= ic;
                } else {
                    let id = p.it_dis * ((smax(r(TIMER), 0.0, 0.005) - 0.0025) / p.it_dis.max(1e-12)).cr_tanh();
                    i[TIMER] += id;
                    i[GND] -= id;
                }
                // timer: a 100 MOhm bleed (a DC path for the pin: while the timer source is on it is a current source
                // into the capacitor alone) and a soft clamp half a volt above the trip; neither touches the charge
                // curve up to the trip (17 nA and 0 at 1.72 V against the 80 uA charge current)
                let tb = r(TIMER) / 1e8;
                i[TIMER] += tb;
                i[GND] -= tb;
                if p.v_timer > 0.0 {
                    let hi = 0.5 * spos(r(TIMER) - (p.v_timer + 0.5), 0.05);
                    i[TIMER] += hi;
                    i[GND] -= hi;
                }
                let gp = if st.pgd { 1.0 / p.r_pgd_on } else { 1.0 / p.r_pgd_off };
                let ip = gp * r(PGD);
                i[PGD] += ip;
                i[GND] -= ip;
            }
            Var::Ideal => {
                let vg = r(GATE);
                let vin = r(SENSE);
                let vout = r(OUT);
                let bleed = (vg - vin) / 1e8;
                i[GATE] += bleed;
                i[SENSE] -= bleed;
                if st.run && !st.rev {
                    let src = p.ig_on * up;
                    i[SENSE] += src;
                    i[GATE] -= src;
                    let cl = 0.5 * spos(vg - (vin + p.vg_max), 0.01);
                    i[GATE] += cl;
                    i[SENSE] -= cl;
                    let drop = vin - vout;
                    let fb = p.i_fb_max * (p.k_fb * spos(p.v_fwd - drop, 0.002) / p.i_fb_max.max(1e-12)).cr_tanh();
                    i[GATE] += fb;
                    i[SENSE] -= fb;
                } else {
                    // off or reverse: pull the gate to IN (current limit ig_off, r_off near the source); below the
                    // source it turns into a small source that holds the gate at IN (a DC path for the gate node)
                    let g = p.ig_off * ((smax(vg - vin, 0.0, 0.002) - 0.001) / (p.r_off * p.ig_off.max(1e-12))).cr_tanh();
                    i[GATE] += g;
                    i[SENSE] -= g;
                }
                // the gate-input diode from IN to GATE (the external FET's gate cannot be driven below its source):
                // keeps the forward-drop loop from pulling the gate negative when the input is at zero
                let low = 0.5 * spos((vin - 0.6) - vg, 0.01);
                i[GATE] -= low;
                i[SENSE] += low;
                if p.v_fgd > 0.0 {
                    let gp = if st.pgd { 1.0 / p.r_pgd_on } else { 1.0 / p.r_pgd_off };
                    let ip = gp * r(PGD);
                    i[PGD] += ip;
                    i[GND] -= ip;
                }
            }
        }
    }
}

impl Device for HsCtl {
    fn setup(&mut self, s: &mut Setup) {
        let lim: Vec<(usize, usize)> = match self.var {
            Var::Hotswap => vec![(GATE, OUT)],
            Var::Ideal => vec![(GATE, SENSE)],
        };
        self.fd = FdLim::new(s, &self.n, &lim, 0.02).fine();
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        let (var, p, st) = (self.var, self.p.clone(), self.st);
        self.fd.load(cx, |v, i| HsCtl::currents(var, &p, v, st, i));
    }
    fn event(&self, a: &AcceptCtx) -> bool {
        !a.dc && self.next_state(a.x) != self.st
    }
    fn accept(&mut self, a: &AcceptCtx) -> bool {
        let next = self.next_state(a.x);
        let changed = next != self.st;
        self.st = next;
        changed
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        let xp: [f64; 11] = std::array::from_fn(|k| x[self.n[k]]);
        let mut i = [0.0; 11];
        HsCtl::currents(self.var, &self.p, &xp, self.st, &mut i);
        for k in 0..11 {
            out[k] = i[k];
        }
    }
    fn save(&self) -> Vec<f64> {
        vec![self.st.run as u8 as f64, self.st.rev as u8 as f64, self.st.fault as u8 as f64, self.st.pgd as u8 as f64, self.st.src as u8 as f64]
    }
    fn restore(&mut self, s: &[f64]) {
        if s.len() >= 5 {
            self.st = St { run: s[0] != 0.0, rev: s[1] != 0.0, fault: s[2] != 0.0, pgd: s[3] != 0.0, src: s[4] != 0.0 };
        }
    }
    fn readouts(&self, _x: &[f64], out: &mut Vec<(&'static str, f64)>) {
        out.push(("on", (self.st.run && !self.st.fault && !self.st.rev) as u8 as f64));
        out.push(("fault", self.st.fault as u8 as f64));
        out.push(("pgd", self.st.pgd as u8 as f64));
    }
}
