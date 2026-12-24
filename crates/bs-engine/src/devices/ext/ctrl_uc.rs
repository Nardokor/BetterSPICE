//! `uc384x`: the UC3842 / UC3843 family of peak-current-mode PWM controllers, pin for pin (DIP order COMP, FB, CS, RTCT,
//! GND, OUT, VCC, VREF). The live view's stand-in for vendor UC384x subcircuits (`subckt` with an `equiv` of this type);
//! the blocks are the datasheet's (TI SLUS223 block diagram) and every number is a parameter:
//!
//! - UVLO on VCC (`uvlo_on` / `uvlo_off`); below it the output is low, VREF is off (`ref_roff` to GND) and VCC draws
//!   `iq_off`, above it `iq_on`. A clamp (`vz`, `rz`) holds VCC like the internal zener.
//! - VREF: `vref` behind `ref_rout`, current limit `ref_ilim`, the current drawn from VCC; line regulation `ref_lnr` (V per
//!   V of VCC away from `ref_vnom`, 0 by default).
//! - Error amplifier: transconductance `ea_gm` from FB against `ea_ratio` x V(VREF) (the 2.5 V internal reference) into
//!   COMP, output resistance `ea_rout` and capacitance `ea_cout`, source / sink limits `ea_isrc` / `ea_isink`, COMP held
//!   between `ea_vlo` and `ea_vhi`.
//! - Oscillator: RT/CT on RTCT charges from VREF through the external RT; at `osc_hi` the part sinks `idis` (after
//!   `osc_td`, as a first-order lag of time constant `osc_tau`, the way the discharge transistor turns on) until RTCT
//!   falls to `osc_lo` (then off with the time constant `osc_tau_off`). The discharge time is the output's dead time.
//! - PWM latch: set during a discharge while the current comparator is released, reset (reset wins) when V(CS) rises 2 mV above
//!   min(max((V(COMP) - `cs_off`) / `cs_gain`, 0), `cs_max`), with V(COMP) at or below `cs_off` from 2 mV below 0 V (the
//!   shutdown by pulling COMP low, TI SLUS223 7.3.8); OUT is high while the latch is set and the oscillator is
//!   charging. The output turns on `td_on` after the discharge ends and off `tpd` after the current comparator trips.
//!   With `half` 1 every other oscillator period has no pulse (the UC3844 / UC3845 and UCC28C41 toggle).
//! - Output: high side from VCC through `vser` and `ron_hi`, low side `ron_lo` to GND, off resistances `roff_hi` / `roff_lo`,
//!   the switch over `out_tr`.
//!
//! The comparator and oscillator thresholds are located with `event`, as in the other controllers.

use crate::devices::ext::common::*;
use crate::circuit::Part;
use crate::device::{Cap2, Device, DigitalValue, Edge, FdBlock};
use super::DutyMeter;
use crate::diag::Diag;
use crate::engine::{AcceptCtx, LoadCtx, Setup, States};
use crate::math::CrMath as _;
use crate::num::pos;

pub const P_UC: &[&str] = &["COMP", "FB", "CS", "RTCT", "GND", "OUT", "VCC", "VREF"];
const COMP: usize = 0;
const FB: usize = 1;
const CS: usize = 2;
const RTCT: usize = 3;
const GND: usize = 4;
const OUT: usize = 5;
const VCC: usize = 6;
const VREF: usize = 7;

/// Leak of the high-impedance inputs (FB, CS, RTCT) to GND, keeping an unconnected pin defined.
const G_LEAK: f64 = 1e-9;

/// The numbers of the part (datasheet typical values as defaults: UC3843, TI SLUS223).
#[derive(Clone, Copy, Debug)]
pub struct UcP {
    uvlo_on: f64,
    uvlo_off: f64,
    iq_off: f64,
    iq_on: f64,
    vz: f64,
    rz: f64,
    vref: f64,
    ref_rout: f64,
    ref_ilim: f64,
    ref_roff: f64,
    ref_lnr: f64,
    ref_vnom: f64,
    ea_gm: f64,
    ea_rout: f64,
    ea_cout: f64,
    ea_isrc: f64,
    ea_isink: f64,
    ea_vhi: f64,
    ea_vlo: f64,
    ea_ratio: f64,
    cs_off: f64,
    cs_gain: f64,
    cs_max: f64,
    tpd: f64,
    td_on: f64,
    osc_hi: f64,
    osc_lo: f64,
    idis: f64,
    osc_td: f64,
    osc_tau: f64,
    osc_tau_off: f64,
    vser: f64,
    ron_hi: f64,
    ron_lo: f64,
    roff_hi: f64,
    roff_lo: f64,
    out_tr: f64,
    half: bool,
}

impl UcP {
    fn of(p: &Part) -> UcP {
        let n = |k: &str, d: f64| p.num(k, d);
        let uvlo_on = n("uvlo_on", 8.4);
        UcP {
            uvlo_on,
            uvlo_off: n("uvlo_off", (uvlo_on - 0.8).max(0.0)),
            iq_off: n("iq_off", 5e-4),
            iq_on: n("iq_on", 11e-3),
            vz: n("vz", 34.0),
            rz: n("rz", 10.0),
            vref: n("vref", 5.0),
            ref_rout: n("ref_rout", 0.3),
            ref_ilim: n("ref_ilim", 0.1),
            ref_roff: n("ref_roff", 1e5),
            ref_lnr: n("ref_lnr", 0.0),
            ref_vnom: n("ref_vnom", 12.0),
            ea_gm: n("ea_gm", 1.26),
            ea_rout: n("ea_rout", 25e3),
            ea_cout: n("ea_cout", 5e-12),
            ea_isrc: n("ea_isrc", 0.8e-3),
            ea_isink: n("ea_isink", 6e-3),
            ea_vhi: n("ea_vhi", 6.0),
            ea_vlo: n("ea_vlo", 0.7),
            ea_ratio: n("ea_ratio", 0.5),
            cs_off: n("cs_off", 1.4),
            cs_gain: n("cs_gain", 3.0),
            cs_max: n("cs_max", 1.0),
            tpd: n("tpd", 1.5e-7),
            td_on: n("td_on", 5e-8),
            osc_hi: n("osc_hi", 2.8),
            osc_lo: n("osc_lo", 1.1),
            idis: n("idis", 8.3e-3),
            osc_td: n("osc_td", 0.0),
            osc_tau: n("osc_tau", 1e-8),
            osc_tau_off: n("osc_tau_off", p.num("osc_tau", 1e-8)),
            vser: n("vser", 1.2),
            ron_hi: n("ron_hi", 2.0),
            ron_lo: n("ron_lo", 6.0),
            roff_hi: n("roff_hi", 1e5),
            roff_lo: n("roff_lo", 3e5),
            out_tr: n("out_tr", 2e-8),
            half: n("half", 0.0) > 0.5,
        }
    }
}

pub fn specs() -> Vec<Spec> {
    vec![
        gt0("uvlo_on"),
        ge0("uvlo_off"),
        ge0("iq_off"),
        ge0("iq_on"),
        gt0("vz"),
        gt0("rz"),
        gt0("vref"),
        gt0("ref_rout"),
        gt0("ref_ilim"),
        gt0("ref_roff"),
        gt0("ref_vnom"),
        gt0("ea_gm"),
        gt0("ea_rout"),
        ge0("ea_cout"),
        gt0("ea_isrc"),
        gt0("ea_isink"),
        gt0("ea_vhi"),
        ge0("ea_vlo"),
        gt0("ea_ratio"),
        ge0("cs_off"),
        gt0("cs_gain"),
        gt0("cs_max"),
        ge0("tpd"),
        ge0("td_on"),
        gt0("osc_hi"),
        ge0("osc_lo"),
        gt0("idis"),
        ge0("osc_td"),
        gt0("osc_tau"),
        gt0("osc_tau_off"),
        ge0("vser"),
        gt0("ron_hi"),
        gt0("ron_lo"),
        gt0("roff_hi"),
        gt0("roff_lo"),
        gt0("out_tr"),
        range("half", 0.0, 1.0),
    ]
}

/// Smooth limit of `x` to +-`lim` (the shape of the vref `ilim`): x / (1 + (x / lim)^4)^(1/4).
#[inline]
fn lim4(x: f64, lim: f64) -> f64 {
    let r = x / lim;
    x / (1.0 + r * r * r * r).sqrt().sqrt()
}

/// The currents into the part at its pins for pin voltages `v` (absolute), with the discrete state `run`, the discharge
/// weight `wd` and the output weight `wo` (0..1).
fn currents(p: &UcP, v: &[f64], run: bool, wd: f64, wo: f64, i: &mut [f64]) {
    let g = v[GND];
    let (vc, vfb, vcs, vt, vo, vcc, vr) = (v[COMP] - g, v[FB] - g, v[CS] - g, v[RTCT] - g, v[OUT] - g, v[VCC] - g, v[VREF] - g);
    // a current into pin k that leaves at GND
    fn add(i: &mut [f64], k: usize, x: f64) {
        i[k] += x;
        i[GND] -= x;
    }
    // supply: quiescent current (smooth at 0 V) and the clamp
    let iq = if run { p.iq_on } else { p.iq_off };
    add(i, VCC, iq * (vcc / 0.3).cr_tanh() + pos(vcc - p.vz, 0.05) / p.rz);
    // inputs
    add(i, FB, G_LEAK * vfb);
    add(i, CS, G_LEAK * vcs);
    add(i, RTCT, G_LEAK * vt);
    // VREF: on above UVLO (current from VCC), else a resistance to GND
    if run {
        let vset = if p.ref_lnr != 0.0 { p.vref + p.ref_lnr * (vcc - p.ref_vnom) } else { p.vref };
        let iout = lim4((vset - vr) / p.ref_rout, p.ref_ilim);
        i[VREF] -= iout;
        i[VCC] += iout;
    } else {
        add(i, VREF, vr / p.ref_roff);
    }
    // error amplifier
    let mut ic = vc / p.ea_rout + (pos(vc - p.ea_vhi, 0.05) - pos(p.ea_vlo - vc, 0.05)) * 10.0;
    if run {
        let x = p.ea_gm * (p.ea_ratio * vr - vfb);
        ic -= if x > 0.0 { lim4(x, p.ea_isrc) } else { lim4(x, p.ea_isink) };
    }
    add(i, COMP, ic);
    // oscillator discharge (fades out at 0 V so it never pulls RTCT below GND)
    if wd > 0.0 {
        add(i, RTCT, p.idis * wd * (vt.max(0.0) / 0.05).cr_tanh());
    }
    // output stage
    let ih = wo / p.ron_hi * (vcc - p.vser - vo) + (1.0 - wo) / p.roff_hi * (vcc - vo);
    let il = ((1.0 - wo) / p.ron_lo + wo / p.roff_lo) * vo;
    i[VCC] += ih;
    i[OUT] += il - ih;
    i[GND] -= il;
}

/// A first-order lag from `from` towards `target`, starting at `t0` (an RC-filtered step).
#[derive(Clone, Copy, Debug)]
struct Lag {
    from: f64,
    target: f64,
    t0: f64,
    tau: f64,
}

impl Lag {
    fn value(&self, t: f64) -> f64 {
        if t <= self.t0 {
            self.from
        } else {
            self.target + (self.from - self.target) * crate::math::exp(-(t - self.t0) / self.tau)
        }
    }
    /// Head for `v` from `delay` after `t` with the time constant `tau`, starting from the present value.
    fn go(&mut self, t: f64, delay: f64, v: f64, tau: f64) {
        self.from = self.value(t);
        self.target = v;
        self.t0 = t + delay.max(0.0);
        self.tau = tau.max(1e-15);
    }
    fn next_breakpoint(&self, t: f64) -> f64 {
        if t < self.t0 - 1e-18 {
            self.t0
        } else {
            f64::INFINITY
        }
    }
}

pub struct Uc384x {
    id: String,
    nets: Vec<usize>,
    p: UcP,
    fd: FdBlock,
    cout: Cap2,
    run: bool,
    /// PWM latch
    q: bool,
    /// this oscillator period gives no pulse (`half`)
    skip: bool,
    /// discharging (oscillator above osc_hi until it falls to osc_lo)
    dis: bool,
    ed: Lag,
    eo: Edge,
    t_acc: f64,
    cycles: u64,
    /// OUT's duty and period, for the readouts (ctrl.rs DutyMeter)
    duty: DutyMeter,
}

impl Uc384x {
    pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
        let pp = UcP::of(p);
        Ok(Box::new(Uc384x {
            id: p.id.clone(),
            nets: p.nets.clone(),
            p: pp,
            fd: FdBlock::default(),
            cout: Cap2::default(),
            run: false,
            q: false,
            // the first pulse comes with `half` too
            skip: pp.half,
            dis: false,
            ed: Lag { from: 0.0, target: 0.0, t0: -1.0, tau: pp.osc_tau.max(1e-15) },
            eo: Edge::new(0.0, pp.out_tr),
            t_acc: 0.0,
            cycles: 0,
            duty: DutyMeter::default(),
        }))
    }
    fn v(&self, x: &[f64], k: usize) -> f64 {
        x[self.nets[k]] - x[self.nets[GND]]
    }
    fn uv(&self, x: &[f64]) -> bool {
        let vcc = self.v(x, VCC);
        if self.run {
            vcc > self.p.uvlo_off
        } else {
            vcc > self.p.uvlo_on
        }
    }
    /// The current comparator's threshold.
    fn cs_th(&self, x: &[f64]) -> f64 {
        ((self.v(x, COMP) - self.p.cs_off) / self.p.cs_gain).max(0.0).min(self.p.cs_max)
    }
    /// The PWM comparator's output (high resets the latch): CS 2 mV above the threshold. With COMP at or below the two
    /// diode drops `cs_off` the threshold is 0 V and the comparator is high with CS at 0 V (TI SLUS223 7.3.8, the shutdown
    /// by pulling COMP low; a soft start on COMP gives no pulse until COMP rises past them), so there it is high from 2 mV
    /// below 0 V: only a CS driven negative (an AC-coupled ramp) releases it. Before, a COMP pulled low with CS at 0 V ran
    /// the output at full duty (beta hunt HK2).
    fn cs_trip(&self, x: &[f64]) -> bool {
        let margin = if self.v(x, COMP) <= self.p.cs_off { -2e-3 } else { 2e-3 };
        self.v(x, CS) > self.cs_th(x) + margin
    }
}

impl Device for Uc384x {
    fn setup(&mut self, s: &mut Setup) {
        self.fd = FdBlock::new(s, &self.nets);
        self.cout = Cap2::new(s, self.nets[COMP], self.nets[GND]);
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        let (p, run) = (self.p, self.run);
        let (wd, wo) = (self.ed.value(cx.t), self.eo.value(cx.t));
        self.fd.load(cx, |v, i| currents(&p, v, run, wd, wo, i));
        if p.ea_cout > 0.0 {
            self.cout.load(cx, p.ea_cout);
        }
    }
    fn event(&self, a: &AcceptCtx) -> bool {
        if a.dc {
            return false;
        }
        if self.uv(a.x) != self.run {
            return true;
        }
        if !self.run {
            return false;
        }
        let vt = self.v(a.x, RTCT);
        (!self.dis && vt > self.p.osc_hi) || (self.dis && vt < self.p.osc_lo) || (self.q && self.cs_trip(a.x)) || (self.dis && !self.q && !self.cs_trip(a.x))
    }
    fn accept(&mut self, a: &AcceptCtx) -> bool {
        // (the steps below in a closure, so every way out of them passes the output to the duty meter)
        let ch = (|| -> bool {
            let t = a.t;
            self.t_acc = t;
            let x = a.x;
            let run = self.uv(x);
            let mut ch = false;
            if a.dc {
                // the operating point is the start-up state: latch reset, oscillator charging, output low
                ch = run != self.run || self.q || self.dis;
                self.run = run;
                self.q = false;
                self.dis = false;
                self.ed = Lag { from: 0.0, target: 0.0, t0: -1.0, tau: self.ed.tau };
                self.eo = Edge { from: 0.0, target: 0.0, t0: -1.0, tr: self.eo.tr };
                return ch;
            }
            if run != self.run {
                self.run = run;
                ch = true;
                if !run {
                    self.q = false;
                    self.dis = false;
                    self.ed.go(t, 0.0, 0.0, self.p.osc_tau_off);
                    self.eo.go(t, 0.0);
                    return ch;
                }
            }
            if !self.run {
                return ch;
            }
            let vt = self.v(x, RTCT);
            if !self.dis && vt > self.p.osc_hi {
                // discharge: the latch is set (unless the current comparator holds it reset), the output is held low
                self.dis = true;
                self.skip = self.p.half && !self.skip;
                self.ed.go(t, self.p.osc_td, 1.0, self.p.osc_tau);
                self.q = !self.cs_trip(x);
                self.eo.go(t, 0.0);
                ch = true;
            } else if self.dis && vt < self.p.osc_lo {
                // the oscillator pulse ends: a latch the current comparator released during it is set (below)
                if !self.q && !self.cs_trip(x) {
                    self.q = true;
                }
                self.dis = false;
                self.ed.go(t, 0.0, 0.0, self.p.osc_tau_off);
                if self.q && !self.skip {
                    self.eo.go_delayed(t, self.p.td_on, 1.0);
                    self.cycles += 1;
                }
                ch = true;
            }
            // the oscillator pulse (the discharge) sets the latch as long as the current comparator does not reset it (set = osc
            // and not reset, reset wins: the vendor model's SRFLOP and the datasheet's latch). A comparator still tripped at the
            // start of the pulse (an AC-coupled CS ramp at its peak) only delays the set; it used to skip the whole cycle
            if self.dis && !self.q && !self.cs_trip(x) {
                self.q = true;
                ch = true;
            }
            if self.q && self.cs_trip(x) {
                self.q = false;
                if !self.dis {
                    self.eo.go_delayed(t, self.p.tpd, 0.0);
                }
                ch = true;
            }
            ch
        })();
        // the output's duty and period for the readouts (nothing solved depends on it)
        self.duty.watch(&self.eo, a.dc);
        ch
    }
    fn has_breakpoints(&self) -> bool {
        true
    }
    fn next_breakpoint(&self, t: f64) -> f64 {
        self.ed.next_breakpoint(t).min(self.eo.next_breakpoint(t))
    }
    fn pin_currents(&self, x: &[f64], st: &States, out: &mut [f64]) {
        for o in out.iter_mut() {
            *o = 0.0;
        }
        let v: Vec<f64> = self.nets.iter().map(|&k| x[k]).collect();
        currents(&self.p, &v, self.run, self.ed.value(self.t_acc), self.eo.value(self.t_acc), out);
        if self.p.ea_cout > 0.0 {
            let ic = self.cout.current(st);
            out[COMP] += ic;
            out[GND] -= ic;
        }
    }
    fn readouts(&self, x: &[f64], out: &mut Vec<(&'static str, f64)>) {
        out.push(("on", (self.eo.target > 0.5) as u8 as f64));
        out.push(("run", self.run as u8 as f64));
        out.push(("comp", self.v(x, COMP)));
        out.push(("cs_th", self.cs_th(x)));
        out.push(("cycles", self.cycles as f64));
        self.duty.push(self.t_acc, ("OUT_duty", "OUT_period"), out);
    }
    fn digital(&self, out: &mut Vec<DigitalValue>) {
        out.push(DigitalValue::bit("out", self.eo.target > 0.5));
        out.push(DigitalValue::bit("run", self.run));
    }
    fn take_diags(&mut self) -> Vec<Diag> {
        let _ = &self.id;
        Vec::new()
    }
    fn save(&self) -> Vec<f64> {
        let b = |x: bool| x as u8 as f64;
        let mut v = vec![b(self.run), b(self.q), b(self.dis), self.cycles as f64];
        v.extend([self.ed.from, self.ed.target, self.ed.t0, self.eo.from, self.eo.target, self.eo.t0, b(self.skip)]);
        v
    }
    fn restore(&mut self, s: &[f64]) {
        if s.len() < 10 {
            return;
        }
        (self.run, self.q, self.dis) = (s[0] != 0.0, s[1] != 0.0, s[2] != 0.0);
        self.cycles = s[3] as u64;
        self.ed = Lag { from: s[4], target: s[5], t0: s[6], tau: if s[5] > 0.5 { self.p.osc_tau } else { self.p.osc_tau_off }.max(1e-15) };
        self.eo = Edge { from: s[7], target: s[8], t0: s[9], tr: self.eo.tr };
        if let Some(x) = s.get(10) {
            self.skip = self.p.half && *x != 0.0;
        }
    }
}
