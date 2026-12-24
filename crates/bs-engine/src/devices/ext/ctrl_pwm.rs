//! Switching controllers: `pwmctl` (vmode, cmode, hyst, cot, pfc_tm, llc,
//! qr), `ledctl` (buck_cc, boost_cc: peak current at a fixed CS threshold)
//! and the linear `chgctl` (cccv, float).
//!
//! pwmctl pins: VIN, GND, FB, COMP, CS, GATE, SS, EN, RT (+ SW, BOOT, HO, LO
//! for the 13-pin synchronous / half-bridge form).
//! - error amplifier: transconductance `ea_gm` into COMP with output
//!   resistance ea_gain / ea_gm (open-loop gain `ea_gain`), COMP clamped to
//!   0.1 .. 5 V; reference `vref` ramped over `ss_time` after enable;
//! - clock: fixed `fsw`, ticks on breakpoints; GATE on at a tick. With `fsw_v` the frequency is `fsw_v` times V(RT), read at each
//!   tick (vmode, cmode);
//! - vmode: off when the ramp (t - t_tick) / T reaches (V(COMP) - 0.5) / vramp,
//!   at dmax, or when V(CS) > cs_limit (cycle-by-cycle limit after `blanking`);
//! - cmode (UC3843): off when V(CS) > min((V(COMP) - 1.4) / cs_gain, cs_limit)
//!   - slope (t - t_tick) after `blanking`, or at dmax;
//! - hyst: on below vref - vhys / 2 at FB, off above vref + vhys / 2;
//! - cot: on-time `ton` when FB < vref (after toff_min). With `ton_auto` 1 the on-time is the mean duty over `fsw`, at
//!   least `ton`: the frequency of a controller whose on-time follows VOUT / VIN;
//! - pfc_tm (L6562): on-time ton (V(COMP) - 0.5) / vramp, off also at
//!   cs_limit; the next cycle starts when the zero-current detector RT/ZCD
//!   falls below zcd_th (transition mode), or after t_restart;
//! - qr: peak current like cmode, next turn-on at the ZCD valley (RT pin),
//!   at most fmax;
//! - llc: 50 % complementary HO / LO (GATE = HO phase) with deadtime,
//!   frequency fmax - (fmax - fmin) (V(COMP) - 0.5) / vramp (higher COMP =
//!   lower frequency = more gain below resonance).
//!
//! UVLO on VIN (uvlo_on / uvlo_off), EN (1.2 V, 1 Mohm pull-up to VIN).
//! GATE swings VIN (clamped to `vclamp`) .. GND behind 10 V / gate_drive.

use super::{hyst, knee, pidx, supply, supply_i, Out, Pull, LED_VARIANTS, PWM_VARIANTS, CHG_VARIANTS};
use crate::circuit::Part;
use crate::device::{Device, DigitalValue, Edge, G2};
use crate::devices::ext::common::{variant_err, FdLim};
use crate::diag::Diag;
use crate::engine::{AcceptCtx, LoadCtx, Setup, States};
use crate::num::smin;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Vmode,
    Cmode,
    Hyst,
    Cot,
    Pfc,
    Llc,
    Qr,
    Led,
}

const VIN: usize = 0;
const GND: usize = 1;

#[derive(Clone, Copy, Debug)]
struct Ea {
    gm: f64,
    go: f64,
}

/// COMP block nodes: COMP, FB, GND; vref given. Current into the part.
fn ea_i(ea: &Ea, vref: f64, v: &[f64], i: &mut [f64]) {
    let (vc, vfb, vg) = (v[0] - v[2], v[1] - v[2], 0.0);
    let _ = vg;
    let (hi, _) = knee(vc - 5.0, 1e-3);
    let (lo, _) = knee(0.1 - vc, 1e-3);
    let ic = -ea.gm * (vref - vfb) + ea.go * vc + 0.05 * (hi - lo);
    i[0] = ic;
    i[1] = 0.0;
    i[2] = -ic;
}

pub struct PwmCtl {
    id: String,
    nets: Vec<usize>,
    mode: Mode,
    /// pin indices (usize::MAX = absent)
    fb: usize,
    comp: usize,
    cs: usize,
    rt: usize,
    en: usize,
    gate: Out,
    hs: Option<(Out, Out)>,
    pulls: Vec<Pull>,
    ea: Ea,
    fd: FdLim,
    sup: G2,
    // parameters
    vref: f64,
    t_per: f64,
    dmax: f64,
    dmin: f64,
    slope: f64,
    cs_gain: f64,
    cs_limit: f64,
    vcs: f64,
    ss_time: f64,
    uv_on: f64,
    uv_off: f64,
    dt: f64,
    /// dead time before LO turns on
    dt_lo: f64,
    ton: f64,
    blank: f64,
    vramp: f64,
    vhys: f64,
    fmin: f64,
    fmax: f64,
    zcd_th: f64,
    toff_min: f64,
    t_restart: f64,
    iq: f64,
    ton_auto: bool,
    fsw_v: f64,
    // state
    duty_avg: f64,
    run: bool,
    uv: bool,
    en_on: bool,
    on: bool,
    t_start: f64,
    t_tick: f64,
    t_next: f64,
    t_on: f64,
    t_off: f64,
    t_acc: f64,
    cycles: u64,
    diags: Vec<Diag>,
}

impl PwmCtl {
    pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
        let var = p.variant.as_deref().unwrap_or("vmode");
        if !PWM_VARIANTS.contains(&var) {
            return Err(variant_err(p, PWM_VARIANTS));
        }
        let mode = match var {
            "vmode" => Mode::Vmode,
            "cmode" => Mode::Cmode,
            "hyst" => Mode::Hyst,
            "cot" => Mode::Cot,
            "pfc_tm" => Mode::Pfc,
            "llc" => Mode::Llc,
            _ => Mode::Qr,
        };
        let names = super::P_PWM;
        let i = |s: &str| pidx(names, s);
        let sync = p.nets.len() >= 13;
        Self::make(p, mode, i("FB"), i("COMP"), i("CS"), i("GATE"), i("RT"), i("EN"), &[i("SS")], sync)
    }
    pub fn build_led(p: &Part) -> Result<Box<dyn Device>, Diag> {
        let var = p.variant.as_deref().unwrap_or("buck_cc");
        if !LED_VARIANTS.contains(&var) {
            return Err(variant_err(p, LED_VARIANTS));
        }
        // VIN, GND, CS, GATE, DIM: DIM plays EN
        Self::make(p, Mode::Led, usize::MAX, usize::MAX, 2, 3, usize::MAX, 4, &[], false)
    }
    #[allow(clippy::too_many_arguments)]
    fn make(p: &Part, mode: Mode, fb: usize, comp: usize, cs: usize, gate: usize, rt: usize, en: usize, extra: &[usize], sync: bool) -> Result<Box<dyn Device>, Diag> {
        let fsw = p.num("fsw", if mode == Mode::Led { 1e5 } else { 2e5 });
        let gd = p.num("gate_drive", 1.0);
        let rs = 10.0 / gd;
        let vclamp = p.num("vclamp", 15.0);
        let n = &p.nets;
        let gate_o = Out::new(n, gate, VIN, GND, rs, 0.7 * rs, 10e-9, vclamp);
        let hs = sync.then(|| (Out::new(n, 11, 10, 9, rs, 0.7 * rs, 10e-9, f64::INFINITY), Out::new(n, 12, VIN, GND, rs, 0.7 * rs, 10e-9, vclamp)));
        let mut pulls = Vec::new();
        for &k in [fb, cs, rt].iter().chain(extra) {
            if k != usize::MAX {
                pulls.push(Pull::new(k, GND, if k == fb { 1e8 } else { 1e7 }));
            }
        }
        if en != usize::MAX {
            pulls.push(Pull::new(en, VIN, 1e6));
        }
        let gm = p.num("ea_gm", 1e-3);
        let gain = p.num("ea_gain", 1e4);
        let uv_on = p.num("uvlo_on", 4.5);
        Ok(Box::new(PwmCtl {
            id: p.id.clone(),
            nets: n.clone(),
            mode,
            fb,
            comp,
            cs,
            rt,
            en,
            gate: gate_o,
            hs,
            pulls,
            ea: Ea { gm, go: gm / gain },
            fd: FdLim::default(),
            sup: G2::default(),
            vref: p.num("vref", if mode == Mode::Pfc { 2.5 } else { 0.8 }),
            t_per: 1.0 / fsw,
            dmax: p.num("dmax", if mode == Mode::Led { 0.95 } else { 0.9 }),
            dmin: p.num("dmin", 0.0),
            slope: p.num("slope", 0.0),
            cs_gain: p.num("cs_gain", 3.0),
            cs_limit: p.num("cs_limit", 1.0),
            vcs: p.num("vcs", 0.2),
            ss_time: p.num("ss_time", if mode == Mode::Led { 0.0 } else { 1e-3 }),
            uv_on,
            uv_off: p.num("uvlo_off", (uv_on - 0.5).max(0.0)),
            dt: p.num("deadtime", 5e-8),
            dt_lo: p.num("dt_lo", p.num("deadtime", 5e-8)),
            ton: p.num("ton", if mode == Mode::Pfc { 10e-6 } else { 1e-6 }),
            blank: p.num("blanking", 1e-7),
            vramp: p.num("vramp", 2.0),
            vhys: p.num("vhys", 0.01),
            fmin: p.num("fmin", 0.5 * fsw),
            fmax: p.num("fmax", 2.0 * fsw),
            zcd_th: p.num("zcd_th", 0.05),
            toff_min: p.num("toff_min", 2e-7),
            t_restart: p.num("t_restart", 50e-6),
            iq: p.num("iq", 2e-3),
            ton_auto: p.num("ton_auto", 0.0) > 0.5,
            fsw_v: p.num("fsw_v", 0.0),
            duty_avg: 0.0,
            run: false,
            uv: false,
            en_on: false,
            on: false,
            t_start: 0.0,
            t_tick: 0.0,
            t_next: f64::INFINITY,
            t_on: -1.0,
            t_off: -1.0,
            t_acc: 0.0,
            cycles: 0,
            diags: Vec::new(),
        }))
    }
    #[inline]
    fn v(&self, x: &[f64], k: usize) -> f64 {
        if k == usize::MAX {
            0.0
        } else {
            x[self.nets[k]] - x[self.nets[GND]]
        }
    }
    fn vref_at(&self, t: f64) -> f64 {
        if !self.run {
            0.0
        } else if self.ss_time <= 0.0 {
            self.vref
        } else {
            self.vref * ((t - self.t_start) / self.ss_time).clamp(0.0, 1.0)
        }
    }
    fn enabled(&self, x: &[f64]) -> (bool, bool) {
        let vin = self.v(x, VIN);
        let uv = if self.uv { vin > self.uv_off } else { vin > self.uv_on };
        let en = self.en == usize::MAX || hyst(self.v(x, self.en), 1.2, 0.1, self.en_on);
        (uv, en)
    }
    fn ton_now(&self) -> f64 {
        if self.ton_auto { (self.duty_avg * self.t_per).max(self.ton) } else { self.ton }
    }
    fn dcmd(&self, x: &[f64]) -> f64 {
        (self.v(x, self.comp) - 0.5) / self.vramp
    }
    fn cs_th(&self, x: &[f64], t: f64) -> f64 {
        match self.mode {
            Mode::Led => self.vcs,
            _ => smin((self.v(x, self.comp) - 1.4) / self.cs_gain, self.cs_limit, 1e-3) - self.slope * (t - self.t_tick).max(0.0),
        }
    }
    fn llc_period(&self, x: &[f64]) -> f64 {
        let k = self.dcmd(x).clamp(0.0, 1.0);
        1.0 / (self.fmax - (self.fmax - self.fmin) * k)
    }
    /// Comparator-driven transition at (x, t): Some(new state).
    fn comparator(&self, x: &[f64], t: f64) -> Option<bool> {
        if !self.run {
            return None;
        }
        let blanked = t < self.t_on + self.blank;
        if self.on {
            let cs = self.v(x, self.cs);
            let off = match self.mode {
                Mode::Vmode => (t - self.t_tick) / self.t_per >= self.dcmd(x) || !blanked && cs > self.cs_limit,
                Mode::Cmode | Mode::Led | Mode::Qr => !blanked && cs > self.cs_th(x, t),
                Mode::Hyst => self.v(x, self.fb) > self.vref_at(t) + 0.5 * self.vhys,
                Mode::Pfc => !blanked && cs > self.cs_limit,
                Mode::Cot | Mode::Llc => false,
            };
            off.then_some(false)
        } else {
            if t < self.t_off + self.toff_min {
                return None;
            }
            let on = match self.mode {
                Mode::Hyst => self.v(x, self.fb) < self.vref_at(t) - 0.5 * self.vhys,
                Mode::Cot => self.v(x, self.fb) < self.vref_at(t),
                Mode::Pfc | Mode::Qr => self.v(x, self.rt) < self.zcd_th && t >= self.t_on + 1.0 / self.fmax,
                _ => false,
            };
            on.then_some(true)
        }
    }
    fn switch(&mut self, t: f64, on: bool, dc: bool) -> bool {
        if on == self.on && !dc {
            return false;
        }
        self.on = on;
        if on {
            if self.ton_auto && self.t_on >= 0.0 && self.t_off > self.t_on && t > self.t_on {
                // the duty of the cycle that ends here, into a mean over 16 cycles
                self.duty_avg += ((self.t_off - self.t_on) / (t - self.t_on) - self.duty_avg) / 16.0;
            }
            self.t_on = t;
            self.cycles += 1;
        } else {
            self.t_off = t;
        }
        let mut ch = self.gate.set(t, on, 0.0, dc);
        if let Some((ho, lo)) = self.hs.as_mut() {
            if on {
                ch |= lo.set(t, false, 0.0, dc);
                ch |= ho.set(t, true, if dc { 0.0 } else { self.dt }, dc);
            } else {
                ch |= ho.set(t, false, 0.0, dc);
                // synchronous rectifier / LLC low side
                ch |= lo.set(t, self.run, if dc { 0.0 } else { self.dt_lo }, dc);
            }
        }
        ch
    }
    /// Time-driven transitions at an accepted t (ticks, max duty, on-time ends).
    fn timed(&mut self, x: &[f64], t: f64) -> bool {
        let eps = 1e-15 + 1e-12 * t.abs();
        let mut ch = false;
        match self.mode {
            Mode::Vmode | Mode::Cmode | Mode::Led => {
                if t >= self.t_next - eps {
                    self.t_tick = self.t_next;
                    if self.fsw_v > 0.0 && self.rt != usize::MAX {
                        self.t_per = 1.0 / (self.fsw_v * self.v(x, self.rt)).clamp(1e3, 2e7);
                    }
                    self.t_next = self.t_tick + self.t_per;
                    let go = match self.mode {
                        Mode::Vmode => self.dcmd(x) > self.dmin.max(1e-3),
                        Mode::Cmode => self.v(x, self.comp) > 1.45,
                        _ => true,
                    };
                    ch |= self.switch(t, go, false);
                } else if self.on && t >= self.t_tick + self.dmax * self.t_per - eps {
                    ch |= self.switch(t, false, false);
                }
            }
            Mode::Cot => {
                if self.on && t >= self.t_on + self.ton_now() - eps {
                    ch |= self.switch(t, false, false);
                }
            }
            Mode::Pfc => {
                let ton = self.ton * self.dcmd(x).clamp(0.0, 1.0);
                if self.on && t >= self.t_on + ton.max(self.blank) - eps {
                    ch |= self.switch(t, false, false);
                } else if !self.on && t >= self.t_off + self.t_restart - eps && self.dcmd(x) > 0.0 {
                    ch |= self.switch(t, true, false);
                }
            }
            Mode::Qr => {
                if self.on && t >= self.t_on + self.dmax / self.fmin - eps {
                    ch |= self.switch(t, false, false);
                } else if !self.on && t >= self.t_off + self.t_restart - eps {
                    ch |= self.switch(t, true, false);
                }
            }
            Mode::Llc => {
                if t >= self.t_next - eps {
                    let half = 0.5 * self.llc_period(x);
                    self.t_tick = self.t_next;
                    self.t_next = self.t_tick + half;
                    let on = !self.on;
                    ch |= self.switch(t, on, false);
                    // complementary half-bridge: both phases with dead time
                    if let Some((ho, lo)) = self.hs.as_mut() {
                        let (d, dl) = (self.dt, self.dt_lo);
                        ch |= ho.set(t, on, if on { d } else { 0.0 }, false);
                        ch |= lo.set(t, !on, if on { 0.0 } else { dl }, false);
                    }
                }
            }
            Mode::Hyst => {}
        }
        ch
    }
    fn stop(&mut self, t: f64, dc: bool) -> bool {
        self.t_next = f64::INFINITY;
        let mut ch = self.switch(t, false, dc);
        if let Some((ho, lo)) = self.hs.as_mut() {
            ch |= ho.set(t, false, 0.0, dc);
            ch |= lo.set(t, false, 0.0, dc);
        }
        ch
    }
}

impl Device for PwmCtl {
    fn setup(&mut self, s: &mut Setup) {
        self.gate.setup(s);
        if let Some((a, b)) = self.hs.as_mut() {
            a.setup(s);
            b.setup(s);
        }
        for p in self.pulls.iter_mut() {
            p.setup(s, &self.nets);
        }
        if self.comp != usize::MAX {
            let n = &self.nets;
            self.fd = FdLim::new(s, &[n[self.comp], n[self.fb], n[GND]], &[(0, 2)], 1.0);
        }
        self.sup = G2::new(s, self.nets[VIN], self.nets[GND]);
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        self.gate.load(cx);
        if let Some((a, b)) = &self.hs {
            a.load(cx);
            b.load(cx);
        }
        for p in &self.pulls {
            p.load(cx);
        }
        if self.comp != usize::MAX {
            let ea = self.ea;
            // the operating point is the start-up state: soft start not begun, reference at 0
            let vr = if cx.dc() { 0.0 } else { self.vref_at(cx.t) };
            self.fd.load(cx, |v, i| ea_i(&ea, vr, v, i));
        }
        supply(&self.sup, cx, self.iq);
    }
    fn event(&self, a: &AcceptCtx) -> bool {
        if a.dc {
            return false;
        }
        let (uv, en) = self.enabled(a.x);
        uv != self.uv || en != self.en_on || self.comparator(a.x, a.t).is_some()
    }
    fn accept(&mut self, a: &AcceptCtx) -> bool {
        let t = a.t;
        self.t_acc = t;
        let (uv, en) = self.enabled(a.x);
        let mut ch = false;
        if uv != self.uv || en != self.en_on || a.dc {
            self.uv = uv;
            self.en_on = en;
            let run = uv && en;
            if run != self.run || a.dc {
                self.run = run;
                if run {
                    // the operating point is the switch-off state at t = 0: start-up (soft start)
                    // happens in the transient, as on the bench
                    self.t_start = t;
                    self.t_next = t;
                    self.t_on = -1.0;
                    self.t_off = -1.0;
                    self.duty_avg = 0.0;
                } else {
                    self.stop(t, a.dc);
                }
                ch = true;
            }
        }
        if a.dc {
            // the operating point is the off state of the switch (GATE low)
            ch |= self.switch(t, false, true);
            if self.run && matches!(self.mode, Mode::Hyst | Mode::Cot | Mode::Pfc | Mode::Qr) {
                self.t_next = f64::INFINITY;
            }
            return ch;
        }
        if !self.run {
            return ch;
        }
        ch |= self.timed(a.x, t);
        if let Some(s) = self.comparator(a.x, t) {
            ch |= self.switch(t, s, false);
        }
        ch
    }
    fn has_breakpoints(&self) -> bool {
        true
    }
    fn next_breakpoint(&self, t: f64) -> f64 {
        let mut b = self.gate.e.next_breakpoint(t);
        if let Some((ho, lo)) = &self.hs {
            b = b.min(ho.e.next_breakpoint(t)).min(lo.e.next_breakpoint(t));
        }
        if !self.run {
            return b;
        }
        let mut c = |x: f64| {
            if x > t + 1e-15 {
                b = b.min(x);
            }
        };
        if self.t_next.is_finite() {
            c(self.t_next);
        }
        if self.ss_time > 0.0 {
            c(self.t_start + self.ss_time);
        }
        if self.on {
            c(self.t_on + self.blank);
            match self.mode {
                Mode::Vmode | Mode::Cmode | Mode::Led => c(self.t_tick + self.dmax * self.t_per),
                Mode::Cot => c(self.t_on + self.ton_now()),
                Mode::Qr => c(self.t_on + self.dmax / self.fmin),
                _ => {}
            }
        } else {
            c(self.t_off + self.toff_min);
            if matches!(self.mode, Mode::Pfc | Mode::Qr) {
                c(self.t_off + self.t_restart);
                c(self.t_on + 1.0 / self.fmax);
            }
        }
        b
    }
    fn has_step_limit(&self) -> bool {
        self.mode == Mode::Pfc
    }
    fn step_limit(&self, _t: f64) -> f64 {
        // the pfc on-time depends on COMP: sample it at least 20 times per on-time. A dynamic limit (asked before every
        // step): `max_step` is read once when the engine is built, while the gate is still off, so it never applied
        if self.on {
            self.ton / 20.0
        } else {
            f64::INFINITY
        }
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        for v in out.iter_mut() {
            *v = 0.0;
        }
        self.gate.currents(x, self.t_acc, out);
        if let Some((a, b)) = &self.hs {
            a.currents(x, self.t_acc, out);
            b.currents(x, self.t_acc, out);
        }
        for p in &self.pulls {
            p.currents(x, out);
        }
        if self.comp != usize::MAX {
            let n = &self.nets;
            let v = [x[n[self.comp]], x[n[self.fb]], x[n[GND]]];
            let mut i = [0.0; 3];
            ea_i(&self.ea, self.vref_at(self.t_acc), &v, &mut i);
            out[self.comp] += i[0];
            out[GND] += i[2];
        }
        let iq = supply_i(&self.sup, x, self.iq);
        out[VIN] += iq;
        out[GND] -= iq;
    }
    fn readouts(&self, x: &[f64], out: &mut Vec<(&'static str, f64)>) {
        out.push(("on", self.on as u8 as f64));
        out.push(("vref", self.vref_at(self.t_acc)));
        if self.comp != usize::MAX {
            out.push(("comp", self.v(x, self.comp)));
        }
        out.push(("cycles", self.cycles as f64));
        // the gate's duty and period (and the synchronous HO / LO pair's), under the pin names
        self.gate.duty.push(self.t_acc, ("GATE_duty", "GATE_period"), out);
        if let Some((ho, lo)) = &self.hs {
            ho.duty.push(self.t_acc, ("HO_duty", "HO_period"), out);
            lo.duty.push(self.t_acc, ("LO_duty", "LO_period"), out);
        }
    }
    fn digital(&self, out: &mut Vec<DigitalValue>) {
        out.push(DigitalValue::bit("gate", self.gate.high()));
        out.push(DigitalValue::bit("run", self.run));
    }
    fn take_diags(&mut self) -> Vec<Diag> {
        let _ = &self.id;
        std::mem::take(&mut self.diags)
    }
    fn save(&self) -> Vec<f64> {
        // a topology edit must not restart the converter (soft start, cycle timing, gate level)
        let b = |x: bool| x as u8 as f64;
        let mut v = vec![b(self.run), b(self.uv), b(self.en_on), b(self.on), self.t_start, self.t_tick, self.t_next, self.t_on, self.t_off, self.cycles as f64];
        let mut e = |o: &Out| v.extend([o.e.from, o.e.target, o.e.t0]);
        e(&self.gate);
        if let Some((h, l)) = &self.hs {
            e(h);
            e(l);
        }
        v.push(self.duty_avg);
        v
    }
    fn restore(&mut self, s: &[f64]) {
        if s.len() < 13 {
            return;
        }
        (self.run, self.uv, self.en_on, self.on) = (s[0] != 0.0, s[1] != 0.0, s[2] != 0.0, s[3] != 0.0);
        (self.t_start, self.t_tick, self.t_next, self.t_on, self.t_off) = (s[4], s[5], s[6], s[7], s[8]);
        self.cycles = s[9] as u64;
        let set = |o: &mut Out, k: usize| o.e = Edge { from: s[k], target: s[k + 1], t0: s[k + 2], tr: o.e.tr };
        set(&mut self.gate, 10);
        if let (Some((h, l)), true) = (self.hs.as_mut(), s.len() >= 19) {
            set(h, 13);
            set(l, 16);
        }
        if s.len() == if self.hs.is_some() { 20 } else { 14 } {
            self.duty_avg = s[s.len() - 1];
        }
    }
}

// ------------------------------------------------------------------ chgctl

#[derive(Clone, Copy, Debug)]
struct ChgP {
    iset: f64,
    ipre: f64,
    vpre: f64,
    vfloat: f64,
    rsense: f64,
    on: f64,
}

/// Nodes: VIN, BAT, GND, CS, GATE. The controller pulls GATE (an external
/// PMOS / PNP pass element from VIN) down with gm times the smaller of the
/// current error (iset rsense - V(CS, BAT)) and the voltage error
/// (vfloat - V(BAT)); 100 k pull-up to VIN turns the pass element off.
fn chg_i(p: &ChgP, v: &[f64], i: &mut [f64]) {
    let (vin, bat, cs, gate) = (v[0], v[1], v[3], v[4]);
    // precharge below vpre, blended smoothly (no discrete state: the op stays one smooth solve)
    let iset = if p.vpre > 0.0 { p.ipre + (p.iset - p.ipre) * crate::num::sigmoid((bat - v[2] - p.vpre) / 0.02) } else { p.iset };
    let ei = iset * p.rsense - (cs - bat);
    let ev = p.vfloat - (bat - v[2]);
    let e = smin(ei * 10.0, ev, 1e-4);
    let (k, _) = knee(e, 1e-3);
    // the sink output stage saturates 0.3 V above GND (it cannot pull GATE below its ground)
    let floor = crate::num::sigmoid((gate - v[2] - 0.3) / 0.05);
    let isink = p.on * smin(2e-2 * k, 1e-3, 1e-5) * floor;
    // GATE: pull-up 100 k to VIN, controlled sink to GND
    let ig = (gate - vin) / 1e5 + isink;
    i[4] = ig;
    i[0] = -(gate - vin) / 1e5;
    i[2] = -isink;
    i[1] = 1e-7 * (bat - v[2]);
    i[3] = 1e-7 * (cs - v[2]);
    i[2] -= i[1] + i[3];
}

/// `chgctl`: linear CC / CV charge controller (`cccv`: Li-ion with
/// precharge below vpre and termination below iterm in CV, recharge 100 mV
/// below vfloat; `float`: lead-acid float charger, no termination). The
/// sense resistor sits between CS and BAT (charge current flows CS -> BAT).
pub struct Chg {
    nets: Vec<usize>,
    fd: FdLim,
    sup: G2,
    float: bool,
    ichg: f64,
    vfloat: f64,
    iterm: f64,
    ipre: f64,
    vpre: f64,
    rsense: f64,
    pre: bool,
    done: bool,
    t_acc: f64,
}

impl Chg {
    pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
        let var = p.variant.as_deref().unwrap_or("cccv");
        if !CHG_VARIANTS.contains(&var) {
            return Err(variant_err(p, CHG_VARIANTS));
        }
        let float = var == "float";
        let ichg = p.num("ichg", 1.0);
        Ok(Box::new(Chg {
            nets: p.nets.clone(),
            fd: FdLim::default(),
            sup: G2::default(),
            float,
            ichg,
            vfloat: p.num("vfloat", if float { 13.6 } else { 4.2 }),
            iterm: p.num("iterm", if float { 0.0 } else { 0.1 * ichg }),
            ipre: p.num("precharge", if float { ichg } else { 0.1 * ichg }),
            vpre: p.num("vpre", if float { 0.0 } else { 3.0 }),
            rsense: p.num("rsense", 0.1),
            pre: false,
            done: false,
            t_acc: 0.0,
        }))
    }
    fn pv(&self) -> ChgP {
        ChgP { iset: self.ichg, ipre: self.ipre, vpre: self.vpre, vfloat: self.vfloat, rsense: self.rsense, on: if self.done { 0.0 } else { 1.0 } }
    }
    fn state(&self, x: &[f64]) -> (bool, bool) {
        let n = &self.nets;
        let bat = x[n[1]] - x[n[2]];
        let ibat = (x[n[3]] - x[n[1]]) / self.rsense;
        let pre = !self.float && if self.pre { bat < self.vpre + 0.1 } else { bat < self.vpre };
        let done = !self.float
            && if self.done {
                bat > self.vfloat - 0.1
            } else {
                bat > self.vfloat - 0.01 && ibat < self.iterm && ibat >= 0.0 && x[n[0]] - x[n[2]] > bat
            };
        (pre, done)
    }
}

impl Device for Chg {
    fn setup(&mut self, s: &mut Setup) {
        let n = &self.nets;
        // GATE is step-limited: its sink saturates flat at 2 mA
        self.fd = FdLim::new(s, &[n[0], n[1], n[2], n[3], n[4]], &[(4, 0)], 0.3);
        self.sup = G2::new(s, n[0], n[2]);
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        let p = self.pv();
        self.fd.load(cx, |v, i| chg_i(&p, v, i));
        supply(&self.sup, cx, 0.5e-3);
    }
    fn event(&self, a: &AcceptCtx) -> bool {
        !a.dc && self.state(a.x) != (self.pre, self.done)
    }
    fn save(&self) -> Vec<f64> {
        vec![self.pre as u8 as f64, self.done as u8 as f64]
    }
    fn restore(&mut self, s: &[f64]) {
        if let [pre, done, ..] = *s {
            self.pre = pre != 0.0;
            self.done = done != 0.0;
        }
    }
    fn accept(&mut self, a: &AcceptCtx) -> bool {
        self.t_acc = a.t;
        if a.uic {
            // `.tran ... uic`: every node at 0 V and no operating point was solved (Engine::uic_start), so this point
            // is not a settled state to take the precharge flag from. It starts clear and the first solved point sets
            // it: a cell above vpre is in CC, as from a DC start.
            self.pre = false;
            self.done = false;
            return false;
        }
        let s = self.state(a.x);
        if s != (self.pre, self.done) {
            // at the operating point only the precharge state is taken (no termination)
            self.pre = s.0;
            if !a.dc {
                self.done = s.1;
            }
            return true;
        }
        false
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        let n = &self.nets;
        let v = [x[n[0]], x[n[1]], x[n[2]], x[n[3]], x[n[4]]];
        let mut i = [0.0; 5];
        chg_i(&self.pv(), &v, &mut i);
        out[..5].copy_from_slice(&i);
        let iq = supply_i(&self.sup, x, 0.5e-3);
        out[0] += iq;
        out[2] -= iq;
    }
    fn readouts(&self, x: &[f64], out: &mut Vec<(&'static str, f64)>) {
        let n = &self.nets;
        out.push(("i_chg", (x[n[3]] - x[n[1]]) / self.rsense));
        out.push(("phase", if self.done { 3.0 } else if self.pre { 0.0 } else if x[n[1]] - x[n[2]] > self.vfloat - 0.02 { 2.0 } else { 1.0 }));
    }
    fn digital(&self, out: &mut Vec<DigitalValue>) {
        out.push(DigitalValue::bit("done", self.done));
    }
}
