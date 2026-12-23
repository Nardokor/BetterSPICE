//! More power and driver ICs (DEVICES_EXT B3 / B5): `boostic` (switching
//! model), `charger` (CC/CV Li-ion), `batprot` (DW01A), `psu_module`,
//! `hbridge2` and `stepdrv`.

use crate::math::CrMath as _;
use crate::num::ClampF;
use super::common::*;
use super::tables;
use crate::checks::DcInfo;
use crate::circuit::Part;
use crate::device::{Cap2, Device, DigitalValue, Edge, FdBlock, G2};
use crate::diag::Diag;
use crate::engine::{AcceptCtx, LoadCtx, Setup, States};
use crate::num::{smax, smin};
use std::f64::consts::PI;

pub const TYPES: &[&str] = &["boostic", "charger", "batprot", "psu_module", "hbridge2", "stepdrv", "offline"];

pub fn owns(kind: &str) -> bool {
    TYPES.contains(&kind)
}

fn idx(p: &Part, n: &str) -> usize {
    tables::names(&p.kind, p.variant.as_deref()).and_then(|t| t.iter().position(|x| *x == n)).unwrap_or_else(|| panic!("{} has no pin {n}", p.kind))
}

pub fn specs(kind: &str) -> Option<Vec<Spec>> {
    Some(match kind {
        "boostic" => vec![gt0("vref"), gt0("fsw"), gt0("ilim"), gt0("ron"), range("dmax", 0.05, 0.98), ge0("ss_time"), ge0("slope")],
        "charger" => vec![gt0("vfloat"), gt0("k_prog"), range("i_term", 0.0, 1.0), gt0("v_trickle"), gt0("vin_min"), gt0("t_reg"), gt0("rth"), any("t_amb")],
        "batprot" => vec![gt0("v_oc"), gt0("v_od"), gt0("v_ocp"), ge0("t_oc"), ge0("t_od"), ge0("t_ocp"), gt0("v_sc")],
        "psu_module" => vec![any("vout"), gt0("pout"), range("eff", 0.05, 1.0), ge0("vin_min"), gt0("vin_max"), gt0("rout"), ge0("ripple"), gt0("fsw")],
        "hbridge2" => vec![gt0("ron"), gt0("ilim"), ge0("deadtime")],
        "stepdrv" => vec![gt0("rsense"), gt0("ilim"), gt0("ron"), gt0("toff"), range("ripple", 0.0, 1.0)],
        "offline" => vec![gt0("ilim"), gt0("fsw"), gt0("vfb"), gt0("rds_on"), gt0("vdss")],
        _ => return None,
    })
}

pub fn dc_info(p: &Part) -> Option<DcInfo> {
    if !owns(&p.kind) {
        return None;
    }
    let n = p.pins.len();
    let groups = if p.kind == "psu_module" && p.variant.as_deref().is_some_and(|v| v == "dcdc_iso" || v == "acdc") {
        vec![vec![0, 1], vec![2, 3]]
    } else {
        vec![(0..n).collect()]
    };
    Some(DcInfo { groups, vbranches: vec![], ibranches: vec![], optional: vec![] })
}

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

// ----------------------------------------------------------------- boostic

pub struct BoostIc {
    nets: Vec<usize>,
    sw: usize,
    gnd: usize,
    fb: usize,
    en: usize,
    vin: usize,
    vout: Option<usize>,
    lo: Contact,
    hi: Option<Contact>,
    /// body diodes of the synchronous form's two MOSFETs (SW -> VOUT across the rectifier, GND -> SW across the low side):
    /// they carry the inductor current in the dead time between the two switches, as in the real part (W1-15: without
    /// them the current had no path for those 10 ns, SW flew to kilovolts and the rectifier closed on an empty inductor)
    body: Option<(Led, Led)>,
    sup: G2,
    en_g: G2,
    vref: f64,
    period: f64,
    ilim: f64,
    dmax: f64,
    ss: f64,
    on: bool,
    t_en: f64,
    t_cycle: f64,
    t_off: f64,
    integ: f64,
    duty: f64,
    sw_on: bool,
    /// peak current command (A) of this cycle, slope compensation (A/s), switch-on time
    icmd: f64,
    slope: f64,
    t_on: f64,
}

impl BoostIc {
    pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
        let sync = p.variant.as_deref() == Some("sync");
        let n = &p.nets;
        let (sw, gnd) = (idx(p, "SW"), idx(p, "GND"));
        let ron = p.num("ron", 0.08);
        let vout = sync.then(|| idx(p, "VOUT"));
        Ok(Box::new(BoostIc {
            nets: n.clone(),
            sw,
            gnd,
            fb: idx(p, "FB"),
            en: idx(p, "EN"),
            vin: idx(p, "VIN"),
            vout,
            lo: Contact::new(n[sw], n[gnd], ron, 1e7, 5e-9, false),
            hi: vout.map(|o| Contact::new(n[sw], n[o], ron, 1e7, 5e-9, false)),
            body: vout.map(|o| (Led::with_is(n[sw], n[o], 1e-12, 1.3), Led::with_is(n[gnd], n[sw], 1e-12, 1.3))),
            sup: G2::default(),
            en_g: G2::default(),
            vref: p.num("vref", 0.6),
            period: 1.0 / p.num("fsw", 1.2e6),
            ilim: p.num("ilim", 4.0),
            dmax: p.num("dmax", 0.9),
            ss: p.num("ss_time", 1e-3),
            on: false,
            t_en: 0.0,
            t_cycle: f64::INFINITY,
            t_off: f64::INFINITY,
            integ: 0.0,
            duty: 0.0,
            sw_on: false,
            icmd: 0.0,
            slope: p.num("slope", 0.3 * p.num("ilim", 4.0) * p.num("fsw", 1.2e6)),
            t_on: 0.0,
        }))
    }
    fn v(&self, x: &[f64], pin: usize) -> f64 {
        x[self.nets[pin]] - x[self.nets[self.gnd]]
    }
    /// Peak current comparator: switch current against the command minus the slope ramp,
    /// after 60 ns of leading-edge blanking.
    fn peak(&self, x: &[f64], t: f64) -> bool {
        let i = self.lo.current_at(x, t);
        i > self.ilim || t > self.t_on + 6e-8 && i > self.icmd - self.slope * (t - self.t_on)
    }
    fn enabled(&self, x: &[f64]) -> bool {
        self.v(x, self.en) > 1.2 && self.v(x, self.vin) > 2.0
    }
    fn set_sw(&mut self, t: f64, on: bool) {
        self.sw_on = on;
        self.lo.go(t, on, 0.0);
        if let Some(h) = self.hi.as_mut() {
            // synchronous rectifier: complementary with a short dead time
            if on {
                h.go(t, false, 0.0);
            } else {
                h.go(t + 10e-9, true, 0.0);
            }
        }
    }
}

impl Device for BoostIc {
    fn setup(&mut self, s: &mut Setup) {
        self.lo.setup(s);
        if let Some(h) = self.hi.as_mut() {
            h.setup(s);
        }
        if let Some((a, b)) = self.body.as_mut() {
            a.setup(s);
            b.setup(s);
        }
        let n = &self.nets;
        self.sup = G2::new(s, n[self.vin], n[self.gnd]);
        self.en_g = G2::new(s, n[self.en], n[self.gnd]);
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        self.lo.load(cx);
        if let Some(h) = &self.hi {
            h.load(cx);
        }
        if let Some((a, b)) = self.body.as_mut() {
            a.load(cx);
            b.load(cx);
        }
        supply(&self.sup, cx, 0.5e-3);
        self.en_g.conductance(cx, 1e-6);
    }
    fn converged(&self, x: &[f64]) -> bool {
        self.body.as_ref().is_none_or(|(a, b)| a.converged(x) && b.converged(x))
    }
    fn event(&self, a: &AcceptCtx) -> bool {
        if a.dc {
            return false;
        }
        // peak current mode: the switch opens when its current reaches the command
        (self.sw_on && self.peak(a.x, a.t)) || self.enabled(a.x) != self.on
    }
    fn save(&self) -> Vec<f64> {
        // a topology edit must not soft-start the converter again
        let b = |x: bool| x as u8 as f64;
        vec![b(self.on), self.t_en, self.t_cycle, self.t_off, self.integ, self.duty, b(self.sw_on), self.icmd, self.t_on, b(self.lo.closed()), b(self.hi.as_ref().is_some_and(|h| h.closed()))]
    }
    fn restore(&mut self, s: &[f64]) {
        if let [on, t_en, t_cycle, t_off, integ, duty, sw_on, icmd, t_on, lo, hi, ..] = *s {
            (self.on, self.t_en, self.t_cycle, self.t_off, self.integ, self.duty) = (on != 0.0, t_en, t_cycle, t_off, integ, duty);
            (self.sw_on, self.icmd, self.t_on) = (sw_on != 0.0, icmd, t_on);
            self.lo.set_now(lo != 0.0);
            if let Some(h) = self.hi.as_mut() {
                h.set_now(hi != 0.0);
            }
        }
    }
    fn accept(&mut self, a: &AcceptCtx) -> bool {
        let t = a.t;
        let mut ch = false;
        let en = self.enabled(a.x);
        if en != self.on {
            self.on = en;
            ch = true;
            if en {
                self.t_en = if a.dc { t - self.ss } else { t };
                self.t_cycle = t;
                self.integ = 0.0;
            } else {
                self.t_cycle = f64::INFINITY;
                self.t_off = f64::INFINITY;
                self.set_sw(t, false);
            }
        }
        if a.dc {
            for c in std::iter::once(&mut self.lo).chain(self.hi.as_mut()) {
                c.accept(t);
            }
            return ch;
        }
        let eps = 1e-15 + t * 1e-13;
        if self.on && t >= self.t_cycle - eps {
            // new cycle: peak current command from a PI loop on FB (sampled once per cycle),
            // the switch opens at the command (peak current mode) or at dmax
            let vr = self.vref * ((t - self.t_en) / self.ss.max(1e-12)).clamp(0.0, 1.0);
            let e = vr - self.v(a.x, self.fb);
            // the command may exceed `ilim` by the whole slope ramp: clamped to `ilim` the ramp took its share off the limit
            // and the switch opened 18 % below it at a duty of 0.6. The comparator holds the switch to `ilim`.
            let top = self.ilim + self.slope * self.dmax * self.period;
            self.integ = (self.integ + e * self.ilim * self.period / 1e-4).clampf(0.0, top);
            self.icmd = (2.0 * self.ilim * e + self.integ).clampf(0.0, top);
            self.t_cycle = t + self.period;
            if self.icmd > 1e-3 * self.ilim {
                self.t_off = t + self.dmax * self.period;
                self.t_on = t;
                self.set_sw(t, true);
            } else {
                self.t_off = f64::INFINITY;
            }
            ch = true;
        }
        if self.sw_on && (t >= self.t_off - eps || self.peak(a.x, t)) {
            self.duty = ((t - self.t_on) / self.period).clamp(0.0, 1.0);
            self.t_off = f64::INFINITY;
            self.set_sw(t, false);
            ch = true;
        }
        ch |= self.lo.accept(t);
        if let Some(h) = self.hi.as_mut() {
            ch |= h.accept(t);
        }
        ch
    }
    fn has_breakpoints(&self) -> bool {
        true
    }
    fn next_breakpoint(&self, t: f64) -> f64 {
        let mut b = self.lo.next_breakpoint(t);
        if let Some(h) = &self.hi {
            b = b.min(h.next_breakpoint(t));
        }
        for x in [self.t_cycle, self.t_off, self.t_on + 6e-8] {
            if x > t {
                b = b.min(x);
            }
        }
        b
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        for v in out.iter_mut() {
            *v = 0.0;
        }
        let i = self.lo.current(x);
        out[self.sw] += i;
        out[self.gnd] -= i;
        if let (Some(h), Some(o)) = (&self.hi, self.vout) {
            let i = h.current(x);
            out[self.sw] += i;
            out[o] -= i;
        }
        if let (Some((dh, dl)), Some(o)) = (&self.body, self.vout) {
            let (ih, il) = (dh.current(x), dl.current(x));
            out[self.sw] += ih - il;
            out[o] -= ih;
            out[self.gnd] += il;
        }
        let iq = supply_i(&self.sup, x, 0.5e-3);
        out[self.vin] += iq;
        out[self.gnd] -= iq;
        let ie = self.en_g.v(x) * 1e-6;
        out[self.en] += ie;
        out[self.gnd] -= ie;
    }
    fn readouts(&self, _x: &[f64], out: &mut Vec<(&'static str, f64)>) {
        out.push(("duty", self.duty));
    }
}

// ----------------------------------------------------------------- charger

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChgState {
    Off,
    Charging,
    Done,
}

#[derive(Clone, Copy, Debug)]
struct ChgP {
    vfloat: f64,
    k_prog: f64,
    v_trickle: f64,
    on: bool,
    /// thermal regulation: the die may dissipate (t_reg - t_amb) / rth (W) in the pass element
    pmax: f64,
}

/// Nodes: BAT, VCC, GND, PROG. Charge current into BAT from VCC.
fn chg_i(p: &ChgP, v: &[f64], i: &mut [f64]) {
    let (vb, vc, vg, vp) = (v[0] - v[2], v[1] - v[2], v[2], v[3] - v[2]);
    let _ = vg;
    // PROG held at 1 V (1 ohm source); Ichg = k_prog / R_PROG = k_prog * I_prog / 1 V
    let ip = (1.0 - vp) / 1.0;
    let ichg = p.k_prog * ip.max(0.0) / 1.0;
    // trickle (0.1 Ichg) below v_trickle, full current above: a 20 mV smooth step, so Newton can cross it
    let icc = ichg * (0.1 + 0.9 * crate::num::sigmoid((vb - p.v_trickle) / 0.02));
    let w = 1e-4 + 1e-3 * ichg;
    let icv = (p.vfloat - vb) / 0.05;
    let ido = (vc - vb) / 0.3;
    // thermal regulation (TP4056 / MCP73831 at t_reg): the current folds back so that
    // (VCC - BAT) * I stays at pmax
    let ith = p.pmax / smax(vc - vb, 0.05, 0.01);
    let ic = if p.on { smax(smin(smin(smin(icc, icv, w), ido, w), ith, w), 0.0, w) } else { 0.0 };
    // the PROG source current comes from VCC and returns through the PROG resistor to GND
    i[0] = -ic;
    i[1] = ic + ip;
    i[2] = 0.0;
    i[3] = -ip;
}

pub struct Charger {
    nets: Vec<usize>,
    bat: usize,
    vcc: usize,
    gnd: usize,
    prog: usize,
    stat: Vec<(usize, G2, bool)>, // (pin, switch to gnd, active-when-charging)
    ce: Option<usize>,
    temp: Option<usize>,
    fd: FdBlock,
    pv: ChgP,
    st: ChgState,
    i_term: f64,
    vin_min: f64,
    sup: G2,
    /// a termination / recharge waiting out its deglitch time: (target state, time it was first seen)
    pend: Option<(ChgState, f64)>,
    /// output capacitance of the BAT pin (100 nF): keeps a charger with no battery, only a resistive load, solvable
    cout: Cap2,
}

/// Termination and recharge deglitch (s): a charge state change between charging and done must hold this long, as on
/// the real parts; without it a charger with no battery (only a resistive load) toggled at one time point.
const CHG_DEGLITCH: f64 = 1e-3;

impl Charger {
    pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
        let mcp = p.variant.as_deref() == Some("mcp73831");
        let (bat, vcc, gnd, prog) = if mcp { (idx(p, "VBAT"), idx(p, "VDD"), idx(p, "VSS"), idx(p, "PROG")) } else { (idx(p, "BAT"), idx(p, "VCC"), idx(p, "GND"), idx(p, "PROG")) };
        let stat = if mcp { vec![(idx(p, "STAT"), G2::default(), true)] } else { vec![(idx(p, "CHRG"), G2::default(), true), (idx(p, "STDBY"), G2::default(), false)] };
        Ok(Box::new(Charger {
            nets: p.nets.clone(),
            bat,
            vcc,
            gnd,
            prog,
            stat,
            ce: (!mcp).then(|| idx(p, "CE")),
            temp: (!mcp).then(|| idx(p, "TEMP")),
            fd: FdBlock::default(),
            pv: ChgP {
                vfloat: p.num("vfloat", 4.2),
                k_prog: p.num("k_prog", if mcp { 1000.0 } else { 1200.0 }),
                v_trickle: p.num("v_trickle", 2.9),
                on: false,
                // junction-to-ambient: SOT-23-5 230 K/W (MCP73831), ESOP-8 with pad about 60 K/W (TP4056)
                pmax: ((p.num("t_reg", 120.0) - p.num("t_amb", 25.0)) / p.num("rth", if mcp { 230.0 } else { 60.0 })).max(1e-3),
            },
            st: ChgState::Off,
            i_term: p.num("i_term", 0.1),
            vin_min: p.num("vin_min", 4.0),
            sup: G2::default(),
            pend: None,
            cout: Cap2::default(),
        }))
    }
    fn v(&self, x: &[f64], pin: usize) -> f64 {
        x[self.nets[pin]] - x[self.nets[self.gnd]]
    }
    fn allowed(&self, x: &[f64]) -> bool {
        let vcc = self.v(x, self.vcc);
        let ce = self.ce.is_none_or(|c| self.v(x, c) > 0.5 * vcc);
        let temp_ok = self.temp.is_none_or(|t| {
            let vt = self.v(x, t);
            vt < 0.05 || (vt > 0.45 * vcc && vt < 0.8 * vcc)
        });
        vcc > self.vin_min && vcc > self.v(x, self.bat) + 0.05 && ce && temp_ok
    }
    fn charge_i(&self, x: &[f64]) -> (f64, f64) {
        let v = [x[self.nets[self.bat]], x[self.nets[self.vcc]], x[self.nets[self.gnd]], x[self.nets[self.prog]]];
        let mut i = [0.0; 4];
        chg_i(&self.pv, &v, &mut i);
        let ichg = self.pv.k_prog * (-i[3]).max(0.0);
        (i[1], ichg)
    }
    fn next(&self, x: &[f64]) -> ChgState {
        if !self.allowed(x) {
            return ChgState::Off;
        }
        let vb = self.v(x, self.bat);
        match self.st {
            ChgState::Charging => {
                let (i, ichg) = self.charge_i(x);
                if vb > self.pv.vfloat - 0.01 && i < self.i_term * ichg {
                    ChgState::Done
                } else {
                    ChgState::Charging
                }
            }
            ChgState::Done => {
                if vb < self.pv.vfloat - 0.15 {
                    ChgState::Charging
                } else {
                    ChgState::Done
                }
            }
            ChgState::Off => ChgState::Charging,
        }
    }
}

impl Device for Charger {
    fn setup(&mut self, s: &mut Setup) {
        let n = &self.nets;
        self.fd = FdBlock::new(s, &[n[self.bat], n[self.vcc], n[self.gnd], n[self.prog]]);
        for (pin, g, _) in self.stat.iter_mut() {
            *g = G2::new(s, n[*pin], n[self.gnd]);
        }
        self.sup = G2::new(s, n[self.vcc], n[self.gnd]);
        self.cout = Cap2::new(s, n[self.bat], n[self.gnd]);
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        let p = self.pv;
        self.fd.load(cx, |v, i| chg_i(&p, v, i));
        self.cout.load(cx, 100e-9);
        let charging = self.st == ChgState::Charging;
        let done = self.st == ChgState::Done;
        for (_, g, when_chg) in &self.stat {
            let low = if *when_chg { charging } else { done };
            g.conductance(cx, if low { 1.0 / 50.0 } else { 1e-9 });
        }
        supply(&self.sup, cx, 0.3e-3);
    }
    fn event(&self, a: &AcceptCtx) -> bool {
        // input lost / restored is located exactly; termination and recharge wait out the deglitch time instead
        let n = self.next(a.x);
        !a.dc && n != self.st && (n == ChgState::Off || self.st == ChgState::Off)
    }
    fn has_breakpoints(&self) -> bool {
        true
    }
    fn next_breakpoint(&self, t: f64) -> f64 {
        match self.pend {
            Some((_, t0)) if t0 + CHG_DEGLITCH > t => t0 + CHG_DEGLITCH,
            _ => f64::INFINITY,
        }
    }
    fn save(&self) -> Vec<f64> {
        // termination latches (Done until the battery sags): keep the charge state
        vec![match self.st {
            ChgState::Off => 0.0,
            ChgState::Charging => 1.0,
            ChgState::Done => 2.0,
        }]
    }
    fn restore(&mut self, s: &[f64]) {
        if let Some(&k) = s.first() {
            self.st = match k as u8 {
                1 => ChgState::Charging,
                2 => ChgState::Done,
                _ => ChgState::Off,
            };
            self.pv.on = self.st == ChgState::Charging;
            self.pend = None;
        }
    }
    fn accept(&mut self, a: &AcceptCtx) -> bool {
        let mut ch = false;
        for _ in 0..3 {
            let n = self.next(a.x);
            if n == self.st {
                self.pend = None;
                break;
            }
            if n != ChgState::Off && self.st != ChgState::Off {
                // the operating point is the start of a charge: it never terminates there
                if a.dc {
                    break;
                }
                match self.pend {
                    Some((p, t0)) if p == n => {
                        if a.t < t0 + CHG_DEGLITCH * (1.0 - 1e-9) {
                            break;
                        }
                    }
                    _ => {
                        self.pend = Some((n, a.t));
                        break;
                    }
                }
            }
            self.pend = None;
            self.st = n;
            ch = true;
        }
        self.pv.on = self.st == ChgState::Charging;
        ch
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        for v in out.iter_mut() {
            *v = 0.0;
        }
        let v = [x[self.nets[self.bat]], x[self.nets[self.vcc]], x[self.nets[self.gnd]], x[self.nets[self.prog]]];
        let mut i = [0.0; 4];
        chg_i(&self.pv, &v, &mut i);
        out[self.bat] += i[0];
        out[self.vcc] += i[1];
        out[self.gnd] += i[2];
        out[self.prog] += i[3];
        let ic = self.cout.current(_st);
        out[self.bat] += ic;
        out[self.gnd] -= ic;
        let charging = self.st == ChgState::Charging;
        let done = self.st == ChgState::Done;
        for (pin, g, when_chg) in &self.stat {
            let low = if *when_chg { charging } else { done };
            let i = g.v(x) * if low { 1.0 / 50.0 } else { 1e-9 };
            out[*pin] += i;
            out[self.gnd] -= i;
        }
        let iq = supply_i(&self.sup, x, 0.3e-3);
        out[self.vcc] += iq;
        out[self.gnd] -= iq;
    }
    fn readouts(&self, x: &[f64], out: &mut Vec<(&'static str, f64)>) {
        out.push(("state", match self.st {
            ChgState::Off => 0.0,
            ChgState::Charging => 1.0,
            ChgState::Done => 2.0,
        }));
        out.push(("i_chg", self.charge_i(x).0));
    }
    fn digital(&self, out: &mut Vec<DigitalValue>) {
        out.push(DigitalValue::bit("charging", self.st == ChgState::Charging));
    }
}

// ----------------------------------------------------------------- batprot

pub struct Batprot {
    nets: Vec<usize>,
    od: Drive,
    oc: Drive,
    sup: G2,
    lv: [Edge; 2],
    v_oc: f64,
    v_od: f64,
    v_ocp: f64,
    v_sc: f64,
    t_oc: f64,
    t_od: f64,
    t_ocp: f64,
    // fault flags: 0 overdischarge, 1 overcurrent, 2 overcharge
    fault: [bool; 3],
    since: [Option<f64>; 3],
    t_acc: f64,
}

impl Batprot {
    pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
        let n = &p.nets;
        // OD, CS, OC, TD, VCC, GND
        Ok(Box::new(Batprot {
            nets: n.clone(),
            od: Drive::new(n[0], n[4], n[5]),
            oc: Drive::new(n[2], n[4], n[5]),
            sup: G2::default(),
            lv: [Edge::new(1.0, 1e-6), Edge::new(1.0, 1e-6)],
            v_oc: p.num("v_oc", 4.25),
            v_od: p.num("v_od", 2.4),
            v_ocp: p.num("v_ocp", 0.15),
            v_sc: p.num("v_sc", 1.35),
            t_oc: p.num("t_oc", 80e-3),
            t_od: p.num("t_od", 40e-3),
            t_ocp: p.num("t_ocp", 10e-3),
            fault: [false; 3],
            since: [None; 3],
            t_acc: 0.0,
        }))
    }
    fn vals(&self, x: &[f64]) -> (f64, f64) {
        let g = x[self.nets[5]];
        (x[self.nets[4]] - g, x[self.nets[1]] - g)
    }
    /// Raw conditions (before delays): [undervoltage, overcurrent, overvoltage, short]
    fn cond(&self, x: &[f64]) -> [bool; 4] {
        let (v, cs) = self.vals(x);
        let uv = if self.fault[0] { v < self.v_od + 0.1 } else { v < self.v_od };
        let oc = if self.fault[1] { cs > 0.5 * self.v_ocp } else { cs > self.v_ocp };
        let ov = if self.fault[2] { v > self.v_oc - 0.1 } else { v > self.v_oc };
        [uv, oc, ov, cs > self.v_sc]
    }
}

impl Device for Batprot {
    fn setup(&mut self, s: &mut Setup) {
        self.od.setup(s);
        self.oc.setup(s);
        self.sup = G2::new(s, self.nets[4], self.nets[5]);
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        self.od.load(cx, 1.0 / 1e3, self.lv[0].value(cx.t), 0.0);
        self.oc.load(cx, 1.0 / 1e3, self.lv[1].value(cx.t), 0.0);
        supply(&self.sup, cx, 3e-6);
    }
    fn event(&self, a: &AcceptCtx) -> bool {
        if a.dc {
            return false;
        }
        let c = self.cond(a.x);
        (0..3).any(|k| c[k] != self.since[k].is_some() && c[k] != self.fault[k]) || (c[3] && !self.fault[1])
    }
    fn accept(&mut self, a: &AcceptCtx) -> bool {
        let t = a.t;
        self.t_acc = t;
        if a.uic {
            // `.tran ... uic` (and the live view's `start: rest`): every node is at 0 V and no operating point was
            // solved, so the all-zero point is not a settled undervoltage and the overdischarge delay t_od has not
            // run. Start from rest (no fault, outputs released); the first transient point starts the delays.
            self.fault = [false; 3];
            self.since = [None; 3];
            for e in self.lv.iter_mut() {
                *e = Edge::new(1.0, e.tr);
            }
            return false;
        }
        let c = self.cond(a.x);
        let delays = [self.t_od, self.t_ocp, self.t_oc];
        let mut ch = false;
        for k in 0..3 {
            if c[k] && !self.fault[k] {
                let s = *self.since[k].get_or_insert(t);
                if a.dc || t - s >= delays[k] - 1e-12 || (k == 1 && c[3]) {
                    self.fault[k] = true;
                    ch = true;
                }
            } else if !c[k] {
                self.since[k] = None;
                if self.fault[k] {
                    self.fault[k] = false;
                    ch = true;
                }
            }
        }
        let od = !(self.fault[0] || self.fault[1]);
        let oc = !self.fault[2];
        for (e, v) in self.lv.iter_mut().zip([od, oc]) {
            let v = v as u8 as f64;
            if e.target != v {
                if a.dc {
                    *e = Edge { from: v, target: v, t0: -1.0, tr: 1e-6 };
                } else {
                    e.go(t, v);
                }
                ch = true;
            }
        }
        ch
    }
    fn has_breakpoints(&self) -> bool {
        true
    }
    fn next_breakpoint(&self, t: f64) -> f64 {
        let delays = [self.t_od, self.t_ocp, self.t_oc];
        let mut b = self.lv[0].next_breakpoint(t).min(self.lv[1].next_breakpoint(t));
        for k in 0..3 {
            if let (Some(s), false) = (self.since[k], self.fault[k]) {
                if s + delays[k] > t {
                    b = b.min(s + delays[k]);
                }
            }
        }
        b
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        for v in out.iter_mut() {
            *v = 0.0;
        }
        for (d, e, pin) in [(&self.od, &self.lv[0], 0), (&self.oc, &self.lv[1], 2)] {
            let (i, ih, il) = d.currents(x, 1e-3, e.value(self.t_acc), 0.0);
            out[pin] += i;
            out[4] += ih;
            out[5] += il;
        }
        let iq = supply_i(&self.sup, x, 3e-6);
        out[4] += iq;
        out[5] -= iq;
    }
    fn readouts(&self, _x: &[f64], out: &mut Vec<(&'static str, f64)>) {
        out.push(("od", self.lv[0].target));
        out.push(("oc", self.lv[1].target));
    }
}

// -------------------------------------------------------------- psu_module

#[derive(Clone, Copy, Debug)]
struct PsuP {
    vout: f64,
    rout: f64,
    eff: f64,
    ok: f64,
    /// output over-current protection: the most current the output sources (A)
    ilim: f64,
}

/// The module's over-current protection as a share of its rated output current pout / vout: the HLK-PM01 datasheet
/// gives 150 to 200 % (and a short-term maximum of 1 A against 0.6 A continuous); the low end is taken.
const PSU_OCP: f64 = 1.5;
/// Averaging time of the output power the rating is judged on (W_RATING): the rating is a continuous one, and the
/// module carries the short charge of its output capacitors at start-up (slow start, OCP) without harm.
const PSU_P_TAU: f64 = 20e-3;

/// Sourced output current `io` (negative: out of OUT+) held at -ilim by the over-current protection: the same value
/// where it is more than 5 % of ilim inside the limit, a C1 quadratic blend over +-5 % of ilim around it.
fn psu_ocp(io: f64, ilim: f64) -> f64 {
    if !ilim.is_finite() {
        return io;
    }
    let k = 0.05 * ilim;
    let x = io + ilim;
    if x >= k {
        io
    } else if x <= -k {
        -ilim
    } else {
        -ilim + (x + k) * (x + k) / (4.0 * k)
    }
}

/// Nodes: OUT+, OUT-, IN+, IN-. Output source vout behind rout, sourcing at most ilim; the input
/// draws the output power / eff (dc: from IN+ to IN-).
fn psu_i(p: &PsuP, v: &[f64], i: &mut [f64]) {
    let vo = v[0] - v[1];
    let vi = (v[2] - v[3]).max(0.5);
    let io = psu_ocp((vo - p.ok * p.vout) / p.rout, p.ilim) + 1e-9 * vo;
    i[0] = io;
    i[1] = -io;
    let pout = smax(-io * vo, 0.0, 1e-6);
    let iin = pout / (p.eff * vi);
    i[2] = iin;
    i[3] = -iin;
}

pub struct PsuModule {
    id: String,
    nets: Vec<usize>,
    pins: [usize; 4],
    en: Option<usize>,
    acdc: bool,
    fd: FdBlock,
    gac: G2,
    en_g: G2,
    pv: PsuP,
    vin_min: f64,
    vin_max: f64,
    pout: f64,
    /// output ripple (V p-p) at fsw, shown when the step resolves it (like `reg`)
    ripple: f64,
    fsw: f64,
    /// the last solve's max step and accepted time, for the pin currents
    ms_last: f64,
    t_acc: f64,
    peak: f64,
    p_out: f64,
    /// output power and sourced current averaged over PSU_P_TAU (the rating check)
    p_avg: f64,
    i_avg: f64,
    warned: bool,
    diags: Vec<Diag>,
}

impl PsuModule {
    pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
        let var = p.variant.as_deref().unwrap_or("dcdc");
        let i = |n: &str| idx(p, n);
        let (pins, en) = match var {
            "dcdc_iso" => ([i("VOUT+"), i("VOUT-"), i("VIN+"), i("VIN-")], None),
            "acdc" => ([i("V+"), i("V-"), i("L"), i("N")], None),
            _ => ([i("VOUT"), i("GND"), i("VIN"), i("GND")], Some(i("EN"))),
        };
        let acdc = var == "acdc";
        Ok(Box::new(PsuModule {
            id: p.id.clone(),
            nets: p.nets.clone(),
            pins,
            en,
            acdc,
            fd: FdBlock::default(),
            gac: G2::default(),
            en_g: G2::default(),
            pv: {
                let (vout, pout) = (p.num("vout", 5.0), p.num("pout", 3.0));
                let ilim = if vout != 0.0 { PSU_OCP * pout / vout.abs() } else { f64::INFINITY };
                PsuP { vout, rout: p.num("rout", 0.05), eff: p.num("eff", 0.75), ok: 0.0, ilim }
            },
            vin_min: p.num("vin_min", if acdc { 85.0 } else { 4.5 }),
            vin_max: p.num("vin_max", if acdc { 265.0 } else { 5.5 }),
            pout: p.num("pout", 3.0),
            ripple: p.num("ripple", 0.05).max(0.0),
            fsw: p.num("fsw", 65e3).max(1.0),
            ms_last: f64::INFINITY,
            t_acc: 0.0,
            peak: 0.0,
            p_out: 0.0,
            p_avg: 0.0,
            i_avg: 0.0,
            warned: false,
            diags: Vec::new(),
        }))
    }
    fn n(&self, k: usize) -> usize {
        self.nets[self.pins[k]]
    }
    /// Model parameters at time t: the output target carries the switching ripple (triangle,
    /// `ripple` V p-p at `fsw`) when the max step resolves it, else the averaged value.
    fn pv_at(&self, t: f64, max_step: f64) -> PsuP {
        let mut p = self.pv;
        if self.ripple > 0.0 && max_step <= 0.1 / self.fsw && p.vout != 0.0 {
            let ph = (t * self.fsw).fract();
            let tri = 2.0 * (2.0 * ph - 1.0).abs() - 1.0;
            p.vout += 0.5 * self.ripple * tri * p.vout.signum();
        }
        p
    }
}

impl Device for PsuModule {
    fn setup(&mut self, s: &mut Setup) {
        let nodes = [self.n(0), self.n(1), if self.acdc { 0 } else { self.n(2) }, if self.acdc { 0 } else { self.n(3) }];
        self.fd = FdBlock::new(s, &nodes);
        self.gac = G2::new(s, self.n(2), self.n(3));
        if let Some(e) = self.en {
            // EN pulled up to VIN (100 k): an open EN enables the module
            self.en_g = G2::new(s, self.nets[e], self.n(2));
        }
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        self.ms_last = cx.max_step;
        let mut p = self.pv_at(cx.t, cx.max_step);
        if self.acdc {
            // resistive emulation on the mains side: G = P / (eff Vrms^2)
            let vrms = (self.peak / 2f64.sqrt()).max(1.0);
            self.gac.conductance(cx, self.p_out / (p.eff * vrms * vrms) + 1e-9);
            p.eff = 1e9; // the output side draws nothing from the fd input nodes
        }
        self.fd.load(cx, |v, i| psu_i(&p, v, i));
        if self.en.is_some() {
            self.en_g.conductance(cx, 1e-5);
        }
    }
    fn accept(&mut self, a: &AcceptCtx) -> bool {
        let h = a.t - a.t_prev;
        self.t_acc = a.t;
        let x = a.x;
        let vin = x[self.n(2)] - x[self.n(3)];
        let ok_old = self.pv.ok;
        let en = self.en.is_none_or(|e| x[self.nets[e]] - x[self.n(1)] > 1.0);
        let ok = if self.acdc {
            // peak detector with 50 ms decay
            self.peak = if a.dc { vin.abs() } else { (self.peak * (-(h.max(0.0)) / 0.05).cr_exp()).max(vin.abs()) };
            self.peak / 2f64.sqrt() > self.vin_min
        } else {
            vin > self.vin_min
        };
        self.pv.ok = if ok && en { 1.0 } else { 0.0 };
        let vo = x[self.n(0)] - x[self.n(1)];
        // the power of the point just solved: with the output state it was solved with (a module that just switched on
        // was judged with its new state against the old solution, 3.4 W from a 2.5 W load at the first step)
        let io = psu_ocp((vo - ok_old * self.pv.vout) / self.pv.rout, self.pv.ilim);
        let p_new = (-io * vo).max(0.0);
        let i_new = (-io).max(0.0);
        if a.dc {
            (self.p_avg, self.i_avg) = (p_new, i_new);
        } else {
            let k = 1.0 - (-(h.max(0.0)) / PSU_P_TAU).cr_exp();
            self.p_avg += k * (p_new - self.p_avg);
            self.i_avg += k * (i_new - self.i_avg);
        }
        // the rated output current: a load that asks for more than the module gives is held at the OCP, where the power can
        // stay below pout (the voltage sags), so the current is judged too
        let i_rated = if self.pv.vout != 0.0 { self.pout / self.pv.vout.abs() } else { f64::INFINITY };
        let ch = (self.pv.ok - ok_old).abs() > 0.5 || (self.acdc && (p_new - self.p_out).abs() > 0.02 * self.p_out.max(0.01));
        self.p_out = p_new;
        if !self.warned && !a.dc {
            let vin_in = if self.acdc { self.peak / 2f64.sqrt() } else { vin };
            if vin_in > self.vin_max {
                self.warned = true;
                self.diags.push(supply_warn(&self.id, vin_in, self.vin_min, self.vin_max, a.t));
            } else if self.p_avg > 1.1 * self.pout {
                // the power averaged over 20 ms: the module's rating is continuous; the inrush of a 100 uF output
                // capacitor at start-up warned of 111 W where the module's slow start and OCP carry it
                self.warned = true;
                self.diags.push(rating(&self.id, "output power", self.p_avg, "W", "pout", self.pout, a.t));
            } else if self.i_avg > 1.1 * i_rated {
                self.warned = true;
                self.diags.push(rating(&self.id, "output current", self.i_avg, "A", "pout / vout", i_rated, a.t));
            }
        }
        ch
    }
    fn max_step(&self) -> f64 {
        if self.acdc {
            1e-3
        } else {
            f64::INFINITY
        }
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        for v in out.iter_mut() {
            *v = 0.0;
        }
        let mut p = self.pv_at(self.t_acc, self.ms_last);
        if self.acdc {
            p.eff = 1e9;
        }
        let v = [x[self.n(0)], x[self.n(1)], x[self.n(2)], x[self.n(3)]];
        let mut i = [0.0; 4];
        psu_i(&p, &v, &mut i);
        for k in 0..4 {
            out[self.pins[k]] += if self.acdc && k >= 2 { 0.0 } else { i[k] };
        }
        if self.acdc {
            let vrms = (self.peak / 2f64.sqrt()).max(1.0);
            let ia = self.gac.v(x) * (self.p_out / (self.pv.eff * vrms * vrms) + 1e-9);
            out[self.pins[2]] += ia;
            out[self.pins[3]] -= ia;
        }
        if let Some(e) = self.en {
            let i = self.en_g.v(x) * 1e-5;
            out[e] += i;
            out[self.pins[2]] -= i;
        }
    }
    fn readouts(&self, x: &[f64], out: &mut Vec<(&'static str, f64)>) {
        out.push(("vout", x[self.n(0)] - x[self.n(1)]));
    }
    fn take_diags(&mut self) -> Vec<Diag> {
        std::mem::take(&mut self.diags)
    }
    fn save(&self) -> Vec<f64> {
        vec![self.peak, self.pv.ok, self.p_out, self.warned as u8 as f64]
    }
    fn restore(&mut self, s: &[f64]) {
        if let [peak, ok, p, w, ..] = *s {
            self.peak = peak;
            self.pv.ok = ok;
            self.p_out = p;
            self.warned = w != 0.0;
        }
    }
}

// ---------------------------------------------------------------- hbridge2

/// One half-bridge output: high-side to VM, low-side to GND, body diodes.
struct Half {
    pin: usize,
    hi: Contact,
    lo: Contact,
    dh: Led,
    dl: Led,
}

pub struct Hbridge2 {
    nets: Vec<usize>,
    halves: Vec<Half>,
    ins: Vec<usize>,
    vm: usize,
    gnd: usize,
    ctl_ref: usize,
    pwm_dir: bool,
    lv: u32,
    deadtime: f64,
    sup: G2,
    t_acc: f64,
    /// overcurrent protection per bridge (DRV8833): a switch current above `ilim` turns
    /// that bridge off until `ocp[ch]` (retry after OCP_RETRY)
    ilim: f64,
    ocp: [f64; 2],
    ocp_on: [bool; 2],
    id: String,
    warned: bool,
    diags: Vec<Diag>,
}

/// DRV8833 overcurrent retry time (tOCR).
const OCP_RETRY: f64 = 1.6e-3;

impl Hbridge2 {
    pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
        let pwm_dir = p.variant.as_deref() == Some("pwm_dir");
        let n = &p.nets;
        let i = |s: &str| idx(p, s);
        let ron = 0.5 * p.num("ron", 0.36);
        let (outs, ins, vm, gnd, ctl_ref): (Vec<usize>, Vec<usize>, usize, usize, usize) = if pwm_dir {
            (
                vec![i("AO1"), i("AO2"), i("BO1"), i("BO2")],
                vec![i("AIN1"), i("AIN2"), i("PWMA"), i("BIN1"), i("BIN2"), i("PWMB"), i("STBY")],
                i("VM"),
                i("GND"),
                i("VCC"),
            )
        } else {
            (vec![i("AOUT1"), i("AOUT2"), i("BOUT1"), i("BOUT2")], vec![i("AIN1"), i("AIN2"), i("BIN1"), i("BIN2"), i("nSLEEP")], i("VM"), i("GND"), usize::MAX)
        };
        let halves = outs
            .iter()
            .map(|&o| Half {
                pin: o,
                hi: Contact::new(n[o], n[vm], ron, 1e8, 20e-9, false),
                lo: Contact::new(n[o], n[gnd], ron, 1e8, 20e-9, false),
                dh: Led::with_is(n[o], n[vm], 1e-12, 1.3),
                dl: Led::with_is(n[gnd], n[o], 1e-12, 1.3),
            })
            .collect();
        Ok(Box::new(Hbridge2 {
            nets: n.clone(),
            halves,
            ins,
            vm,
            gnd,
            ctl_ref,
            pwm_dir,
            lv: 0,
            deadtime: p.num("deadtime", 2e-7),
            sup: G2::default(),
            t_acc: 0.0,
            ilim: p.num("ilim", 2.0),
            ocp: [f64::NEG_INFINITY; 2],
            ocp_on: [false; 2],
            id: p.id.clone(),
            warned: false,
            diags: Vec::new(),
        }))
    }
    /// Largest switch current (high or low side, either direction) of bridge `ch` at time t.
    fn sw_i(&self, x: &[f64], t: f64, ch: usize) -> f64 {
        self.halves[2 * ch..2 * ch + 2].iter().map(|h| h.hi.current_at(x, t).abs().max(h.lo.current_at(x, t).abs())).fold(0.0, f64::max)
    }
    fn read(&self, x: &[f64]) -> u32 {
        let g = x[self.nets[self.gnd]];
        let th = if self.ctl_ref == usize::MAX { 1.4 } else { 0.5 * (x[self.nets[self.ctl_ref]] - g) };
        let mut b = 0;
        for (k, &p) in self.ins.iter().enumerate() {
            if x[self.nets[p]] - g > th {
                b |= 1 << k;
            }
        }
        b
    }
    /// Per half: (high on, low on); both false = high-Z.
    fn states(&self, b: u32) -> [(bool, bool); 4] {
        let bit = |k: u32| b >> k & 1 == 1;
        let mut s = [(false, false); 4];
        if self.pwm_dir {
            if !bit(6) {
                return s; // standby
            }
            for (ch, base) in [(0usize, 0u32), (1, 3)] {
                let (in1, in2, pwm) = (bit(base), bit(base + 1), bit(base + 2));
                let (o1, o2) = match (in1, in2, pwm) {
                    (true, true, _) => ((false, true), (false, true)),
                    (_, _, false) if in1 || in2 => ((false, true), (false, true)),
                    (true, false, true) => ((true, false), (false, true)),
                    (false, true, true) => ((false, true), (true, false)),
                    _ => ((false, false), (false, false)),
                };
                s[2 * ch] = o1;
                s[2 * ch + 1] = o2;
            }
        } else {
            if !bit(4) {
                return s; // nSLEEP low
            }
            for ch in 0..2usize {
                let (in1, in2) = (bit(2 * ch as u32), bit(2 * ch as u32 + 1));
                let (o1, o2) = match (in1, in2) {
                    (false, false) => ((false, false), (false, false)),
                    (true, false) => ((true, false), (false, true)),
                    (false, true) => ((false, true), (true, false)),
                    (true, true) => ((false, true), (false, true)),
                };
                s[2 * ch] = o1;
                s[2 * ch + 1] = o2;
            }
        }
        s
    }
}

impl Device for Hbridge2 {
    fn setup(&mut self, s: &mut Setup) {
        for h in self.halves.iter_mut() {
            h.hi.setup(s);
            h.lo.setup(s);
            h.dh.setup(s);
            h.dl.setup(s);
        }
        self.sup = G2::new(s, self.nets[self.vm], self.nets[self.gnd]);
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        for h in self.halves.iter_mut() {
            h.hi.load(cx);
            h.lo.load(cx);
            h.dh.load(cx);
            h.dl.load(cx);
        }
        supply(&self.sup, cx, 1e-3);
    }
    fn converged(&self, x: &[f64]) -> bool {
        self.halves.iter().all(|h| h.dh.converged(x) && h.dl.converged(x))
    }
    fn event(&self, a: &AcceptCtx) -> bool {
        !a.dc && (self.read(a.x) != self.lv || (0..2).any(|c| !self.ocp_on[c] && self.sw_i(a.x, a.t, c) > self.ilim))
    }
    fn accept(&mut self, a: &AcceptCtx) -> bool {
        let t = a.t;
        self.t_acc = t;
        let b = self.read(a.x);
        let mut ch = false;
        let mut redo = b != self.lv || a.dc;
        if !a.dc {
            for c in 0..2 {
                if self.ocp_on[c] && t >= self.ocp[c] - 1e-12 {
                    self.ocp_on[c] = false; // retry
                    redo = true;
                } else if !self.ocp_on[c] {
                    let i = self.sw_i(a.x, t, c);
                    if i > self.ilim {
                        self.ocp_on[c] = true;
                        self.ocp[c] = t + OCP_RETRY;
                        redo = true;
                        if !self.warned {
                            self.warned = true;
                            self.diags.push(rating(&self.id, "output current (overcurrent shutdown)", i, "A", "ilim", self.ilim, t));
                        }
                    }
                }
            }
        }
        if redo {
            self.lv = b;
            let mut st = self.states(b);
            for c in 0..2 {
                if self.ocp_on[c] {
                    st[2 * c] = (false, false);
                    st[2 * c + 1] = (false, false);
                }
            }
            let dt = self.deadtime;
            for (h, (on_h, on_l)) in self.halves.iter_mut().zip(st) {
                for (c, on) in [(&mut h.hi, on_h), (&mut h.lo, on_l)] {
                    if a.dc {
                        ch |= c.closed() != on;
                        c.set_now(on);
                    } else if c.closed() != on {
                        // opening first, closing after the dead time
                        c.go(if on { t + dt } else { t }, on, 0.0);
                        ch = true;
                    }
                }
            }
        }
        for h in self.halves.iter_mut() {
            ch |= h.hi.accept(t);
            ch |= h.lo.accept(t);
        }
        ch
    }
    fn has_breakpoints(&self) -> bool {
        true
    }
    fn next_breakpoint(&self, t: f64) -> f64 {
        let b = self.halves.iter().map(|h| h.hi.next_breakpoint(t).min(h.lo.next_breakpoint(t))).fold(f64::INFINITY, f64::min);
        (0..2).filter(|&c| self.ocp_on[c] && self.ocp[c] > t).map(|c| self.ocp[c]).fold(b, f64::min)
    }
    fn take_diags(&mut self) -> Vec<Diag> {
        std::mem::take(&mut self.diags)
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        for v in out.iter_mut() {
            *v = 0.0;
        }
        for h in &self.halves {
            let ih = h.hi.current(x) + h.dh.current(x);
            let il = h.lo.current(x) - h.dl.current(x);
            out[h.pin] += ih + il;
            out[self.vm] -= ih;
            out[self.gnd] -= il;
        }
        let iq = supply_i(&self.sup, x, 1e-3);
        out[self.vm] += iq;
        out[self.gnd] -= iq;
    }
    fn readouts(&self, x: &[f64], out: &mut Vec<(&'static str, f64)>) {
        // load current of bridge A (out1 -> out2) and B
        const N: [&str; 2] = ["i_a", "i_b"];
        for ch in 0..2 {
            let h = &self.halves[2 * ch];
            let i = -(h.hi.current(x) + h.dh.current(x) + h.lo.current(x) - h.dl.current(x));
            out.push((N[ch], i));
        }
    }
    fn digital(&self, out: &mut Vec<DigitalValue>) {
        out.push(DigitalValue::bus("in", self.ins.len() as u8, self.lv as u64));
    }
}

// ----------------------------------------------------------------- stepdrv

#[derive(Clone, Copy, Debug)]
struct StepP {
    ia: f64,
    ib: f64,
    en: f64,
}

/// Nodes: 1A, 1B, 2A, 2B, VMOT, GND. Winding currents forced to the targets
/// (chopper average) within the VMOT compliance; VMOT supplies the power.
fn step_i(p: &StepP, v: &[f64], i: &mut [f64]) {
    let vm = (v[4] - v[5]).max(0.1);
    let mut pw = 0.0;
    for (k, it) in [(0usize, p.ia), (2, p.ib)] {
        let vw = v[k] - v[k + 1];
        // the bridge forces the phase current; when the winding needs more than VMOT the
        // body diodes clamp it at +-(VMOT + 0.7 V) and carry the difference
        // hyperbolic knee (not exponential): Newton from beyond the knee converges in a few
        // iterations instead of crawling back one thermal voltage per step under trap ringing
        let w = 0.1;
        let knee = |x: f64| 0.5 * (x + (x * x + w * w).sqrt());
        let (cp, cn) = (knee(vw - vm - 0.7), knee(-vw - vm - 0.7));
        // 10 k Norton output conductance (positive: the current falls as the winding voltage
        // rises; the old +1 uS term was a negative resistance across the winding, which the
        // trapezoidal rule turned into growing ringing). Body diodes: 0.5 ohm beyond the knee.
        let iw = p.en * it - (cp - cn) / 0.5 - 1e-4 * vw;
        // current out of xA into the winding and back into xB
        i[k] = -iw;
        i[k + 1] = iw;
        pw += vw * iw;
        // the bridge legs reference the winding to the supply rails: a pure common-mode
        // conductance holds the pair midpoint at (VMOT + GND) / 2 (no differential current, so
        // the winding current is unchanged), otherwise the winding nodes float on gmin
        let icm = 0.1 * (0.5 * (v[k] + v[k + 1]) - 0.5 * (v[4] + v[5]));
        i[k] += 0.5 * icm;
        i[k + 1] += 0.5 * icm;
        i[4] -= 0.5 * icm;
        i[5] -= 0.5 * icm;
    }
    let isup = smax(pw, 0.0, 1e-6) / vm;
    i[4] += isup;
    i[5] = -i[4] - (i[0] + i[1] + i[2] + i[3]);
}

/// Chopper (ripple) form, transient only: each bridge drives its winding with `drive`
/// (+1 / -1: +-VMOT, 0: slow decay, both low sides on) behind 2 ron; body-diode clamps and
/// the common-mode reference as in `step_i`.
fn step_sw_i(drive: [f64; 2], ron: f64, en: f64, v: &[f64], i: &mut [f64]) {
    let vm = (v[4] - v[5]).max(0.1);
    let mut pw = 0.0;
    for (k, d) in [(0usize, drive[0]), (2, drive[1])] {
        let vw = v[k] - v[k + 1];
        let w = 0.1;
        let knee = |x: f64| 0.5 * (x + (x * x + w * w).sqrt());
        let (cp, cn) = (knee(vw - vm - 0.7), knee(-vw - vm - 0.7));
        let iw = en * (d * vm - vw) / (2.0 * ron) - (cp - cn) / 0.5 - 1e-4 * vw;
        i[k] = -iw;
        i[k + 1] = iw;
        pw += vw * iw;
        let icm = 0.1 * (0.5 * (v[k] + v[k + 1]) - 0.5 * (v[4] + v[5]));
        i[k] += 0.5 * icm;
        i[k + 1] += 0.5 * icm;
        i[4] -= 0.5 * icm;
        i[5] -= 0.5 * icm;
    }
    let isup = smax(pw, 0.0, 1e-6) / vm;
    i[4] += isup;
    i[5] = -i[4] - (i[0] + i[1] + i[2] + i[3]);
}

pub struct Stepdrv {
    /// chopper form (`ripple` = 1): fixed off-time `toff` slow decay when a phase current
    /// reaches its target
    ripple: bool,
    tran: bool,
    ron: f64,
    toff: f64,
    drive: [f64; 2],
    off_until: [f64; 2],
    t_onp: [f64; 2],
    nets: Vec<usize>,
    fd: FdBlock,
    sup: G2,
    a4988: bool,
    rsense: f64,
    ilim_p: f64,
    ilim: f64,
    lv: u32,
    pos: i64,
    pv: StepP,
    ea: Edge,
    eb: Edge,
    t_acc: f64,
}

// pin indices: EN, MS1, MS2, MS3, RST, SLP, STEP, DIR, VMOT, GND, 1A, 1B, 2A, 2B, VDD, VREF
const S_EN: u32 = 0;
const S_RST: u32 = 4;
const S_SLP: u32 = 5;
const S_STEP: u32 = 6;
const S_DIR: u32 = 7;

impl Stepdrv {
    pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
        let a4988 = p.variant.as_deref() != Some("drv8825");
        Ok(Box::new(Stepdrv {
            ripple: p.num("ripple", 0.0) > 0.5,
            tran: false,
            ron: p.num("ron", 0.32),
            toff: p.num("toff", 20e-6),
            drive: [0.0; 2],
            off_until: [0.0; 2],
            t_onp: [0.0; 2],
            nets: p.nets.clone(),
            fd: FdBlock::default(),
            sup: G2::default(),
            a4988,
            rsense: p.num("rsense", 0.1),
            ilim_p: p.num("ilim", 1.0),
            ilim: p.num("ilim", 1.0),
            lv: 0,
            pos: 0,
            pv: StepP { ia: 0.0, ib: 0.0, en: 0.0 },
            ea: Edge::new(0.0, p.num("toff", 20e-6)),
            eb: Edge::new(0.0, p.num("toff", 20e-6)),
            t_acc: 0.0,
        }))
    }
    fn read(&self, x: &[f64]) -> u32 {
        let g = x[self.nets[9]];
        let th = 0.5 * (x[self.nets[14]] - g);
        let mut b = 0;
        for k in 0..8 {
            if x[self.nets[k]] - g > th {
                b |= 1 << k;
            }
        }
        b
    }
    fn micro(&self, b: u32) -> i64 {
        let ms = (b >> 1) & 7; // MS1 bit0, MS2 bit1, MS3 bit2
        if self.a4988 {
            match ms {
                0 => 1,
                1 => 2,
                2 => 4,
                3 => 8,
                _ => 16,
            }
        } else {
            match ms {
                0 => 1,
                1 => 2,
                2 => 4,
                3 => 8,
                4 => 16,
                _ => 32,
            }
        }
    }
    fn targets(&mut self, b: u32, t: f64, dc: bool) {
        // position counted in 1/32 steps; electrical angle = 45 deg + pos * 90 deg / 32
        let th = PI / 4.0 + self.pos as f64 * (PI / 2.0) / 32.0;
        let enabled = b >> S_EN & 1 == 0 && b >> S_SLP & 1 == 1 && b >> S_RST & 1 == 1;
        let (ta, tb) = (self.ilim * th.cr_cos(), self.ilim * th.cr_sin());
        // the chopper moves the phase currents over about toff, not instantly
        for (e, v) in [(&mut self.ea, ta), (&mut self.eb, tb)] {
            if dc {
                *e = Edge { from: v, target: v, t0: -1.0, tr: e.tr };
            } else if e.target != v {
                e.go(t, v);
            }
        }
        self.pv.en = enabled as u8 as f64;
    }
    fn pv_at(&self, t: f64) -> StepP {
        StepP { ia: self.ea.value(t), ib: self.eb.value(t), en: self.pv.en }
    }
    /// Winding currents (out of xA) of the chopper form at x.
    fn iw_sw(&self, x: &[f64]) -> [f64; 2] {
        let n = &self.nets;
        let v = [x[n[10]], x[n[11]], x[n[12]], x[n[13]], x[n[8]], x[n[9]]];
        let mut i = [0.0; 6];
        step_sw_i(self.drive, self.ron, self.pv.en, &v, &mut i);
        [-i[0] + 0.5 * 0.1 * (0.5 * (v[0] + v[1]) - 0.5 * (v[4] + v[5])), -i[2] + 0.5 * 0.1 * (0.5 * (v[2] + v[3]) - 0.5 * (v[4] + v[5]))]
    }
    /// Phase targets now (signed, A).
    fn targets_now(&self) -> [f64; 2] {
        [self.ea.target, self.eb.target]
    }
    /// Chopper decisions at an accepted point.
    fn chop(&mut self, x: &[f64], t: f64) -> bool {
        let iw = self.iw_sw(x);
        let tg = self.targets_now();
        let mut ch = false;
        for k in 0..2 {
            let want = if tg[k].abs() < 1e-6 { 0.0 } else { tg[k].signum() };
            if self.drive[k] != 0.0 {
                // on: off-time once the current reaches the target (after 1 us blanking), or the
                // target changed sign
                if want != self.drive[k] || t > self.t_onp[k] + 1e-6 && iw[k] * want >= tg[k].abs() {
                    self.drive[k] = 0.0;
                    self.off_until[k] = t + self.toff;
                    ch = true;
                }
            } else if want != 0.0 && t >= self.off_until[k] - 1e-12 && iw[k] * want < tg[k].abs() {
                self.drive[k] = want;
                self.t_onp[k] = t;
                ch = true;
            }
        }
        ch
    }
}

impl Device for Stepdrv {
    fn setup(&mut self, s: &mut Setup) {
        let n = &self.nets;
        self.fd = FdBlock::new(s, &[n[10], n[11], n[12], n[13], n[8], n[9]]);
        self.sup = G2::new(s, n[14], n[9]);
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        let p = self.pv_at(cx.t);
        if self.ripple && !cx.dc() {
            let (d, r, en) = (self.drive, self.ron, self.pv.en);
            self.fd.load(cx, |v, i| step_sw_i(d, r, en, v, i));
        } else {
            self.fd.load(cx, |v, i| step_i(&p, v, i));
        }
        supply(&self.sup, cx, 5e-3);
    }
    fn has_breakpoints(&self) -> bool {
        true
    }
    fn next_breakpoint(&self, t: f64) -> f64 {
        let mut b = self.ea.next_breakpoint(t).min(self.eb.next_breakpoint(t));
        if self.ripple {
            for k in 0..2 {
                for x in [self.off_until[k], self.t_onp[k] + 1e-6] {
                    if x > t + 1e-15 {
                        b = b.min(x);
                    }
                }
            }
        }
        b
    }
    fn event(&self, a: &AcceptCtx) -> bool {
        if a.dc {
            return false;
        }
        if self.read(a.x) != self.lv {
            return true;
        }
        if self.ripple {
            let iw = self.iw_sw(a.x);
            let tg = self.targets_now();
            for k in 0..2 {
                if self.drive[k] != 0.0 && a.t > self.t_onp[k] + 1e-6 && iw[k] * self.drive[k] >= tg[k].abs() * 1.001 {
                    return true;
                }
            }
        }
        false
    }
    fn accept(&mut self, a: &AcceptCtx) -> bool {
        self.t_acc = a.t;
        let b = self.read(a.x);
        // VREF sets the current limit when wired (pin above 50 mV)
        let vref = a.x[self.nets[15]] - a.x[self.nets[9]];
        self.ilim = if vref > 0.05 { vref / (if self.a4988 { 8.0 } else { 5.0 } * self.rsense) } else { self.ilim_p };
        let prev = self.lv;
        let ch = b != prev || a.dc;
        if b != prev && !a.dc {
            let rise = b >> S_STEP & 1 == 1 && prev >> S_STEP & 1 == 0;
            if rise && b >> S_RST & 1 == 1 {
                let d = 32 / self.micro(b);
                self.pos += if b >> S_DIR & 1 == 1 { d } else { -d };
            }
            if b >> S_RST & 1 == 0 {
                self.pos = 0;
            }
        }
        self.lv = b;
        self.targets(b, a.t, a.dc);
        let mut ch = ch;
        if self.ripple {
            if a.dc {
                self.drive = [0.0; 2];
                self.off_until = [a.t; 2];
            } else {
                // the chopper switches the target instantly (no averaged slew)
                for e in [&mut self.ea, &mut self.eb] {
                    *e = crate::device::Edge { from: e.target, target: e.target, t0: -1.0, tr: e.tr };
                }
                if !self.tran {
                    // first transient point: start from the averaged op state, phases on
                    self.tran = true;
                    self.off_until = [a.t; 2];
                }
                ch |= self.chop(a.x, a.t);
            }
        }
        ch
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        for v in out.iter_mut() {
            *v = 0.0;
        }
        let n = &self.nets;
        let v = [x[n[10]], x[n[11]], x[n[12]], x[n[13]], x[n[8]], x[n[9]]];
        let mut i = [0.0; 6];
        if self.ripple && self.tran {
            step_sw_i(self.drive, self.ron, self.pv.en, &v, &mut i);
        } else {
            step_i(&self.pv_at(self.t_acc), &v, &mut i);
        }
        for (k, pin) in [10, 11, 12, 13, 8, 9].iter().enumerate() {
            out[*pin] += i[k];
        }
        let iq = supply_i(&self.sup, x, 5e-3);
        out[14] += iq;
        out[9] -= iq;
    }
    fn readouts(&self, _x: &[f64], out: &mut Vec<(&'static str, f64)>) {
        out.push(("step", self.pos as f64 / 32.0));
    }
}

// ----------------------------------------------------------------- offline

#[derive(Clone, Copy, Debug)]
struct OffP {
    ilim: f64,
    vfb: f64,
    rds: f64,
    vreg: f64,
}

/// Nodes: D, S, FB, SUP (BP / VDD), C (integrator). Averaged ON/OFF control:
/// the MOSFET passes the average current I = clamp(k (vfb - V(FB)) + C, 0,
/// ilim / 2) from D to S while V(D) > V(S) (its Rds(on) limits it at low
/// headroom); the supply pin is regulated to vreg from D through 1 k.
fn off_i(p: &OffP, v: &[f64], i: &mut [f64]) {
    let (vd, vs, vfbp, vsup, c) = (v[0], v[1], v[2], v[3], v[4]);
    let e = p.vfb - (vfbp - vs);
    let w = 1e-5;
    let ic = smin(smax(2e-3 * e / 0.01 + c, 0.0, w), 0.5 * p.ilim, w);
    // headroom: the switch cannot pass more than (vd - vs) / rds
    let i_sw = smin(ic, smax(vd - vs, 0.0, 1e-3) / p.rds, w);
    let isup = smax((p.vreg - (vsup - vs)) / 1e3, 0.0, 1e-7) * crate::num::sigmoid((vd - vsup - 1.0) / 0.2);
    i[0] = i_sw + isup;
    i[1] = -i_sw;
    i[2] = 1e-9 * (vfbp - vs);
    i[3] = -isup;
    i[1] -= i[2];
    i[4] = 0.0;
}

pub struct Offline {
    nets: Vec<usize>,
    fd: FdBlock,
    c: usize,
    st: usize,
    h: [usize; 3],
    pv: OffP,
}

impl Offline {
    pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
        Ok(Box::new(Offline {
            nets: p.nets.clone(),
            fd: FdBlock::default(),
            c: 0,
            st: 0,
            h: [0; 3],
            pv: OffP { ilim: p.num("ilim", 0.25), vfb: p.num("vfb", 1.65), rds: p.num("rds_on", 24.0), vreg: if p.variant.as_deref() == Some("flyback") { 10.0 } else { 5.85 } },
        }))
    }
}

impl Device for Offline {
    fn setup(&mut self, s: &mut Setup) {
        // pins: D, S, FB, BP / VDD
        self.c = s.internal("control");
        let n = &self.nets;
        self.fd = FdBlock::new(s, &[n[0], n[1], n[2], n[3], self.c]);
        self.st = s.state_charge();
        self.h = [s.entry(self.c, self.c), s.entry(self.c, n[2]), s.entry(self.c, n[1])];
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        let p = self.pv;
        self.fd.load(cx, |v, i| off_i(&p, v, i));
        // integrator: tau dC/dt = 0.02 (vfb - V(FB))  (A per V s), tiny leak
        let tau = 1e-3;
        let k = 0.02;
        let c = cx.x[self.c];
        cx.m[self.h[0]] += 1e-9;
        cx.m[self.h[1]] += k;
        cx.m[self.h[2]] -= k;
        cx.rhs[self.c] += k * self.pv.vfb;
        let (cq, ag0) = cx.integrate(self.st, tau * c);
        if ag0 != 0.0 {
            cx.m[self.h[0]] += ag0 * tau;
            cx.rhs[self.c] -= cq - ag0 * tau * c;
        }
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        let n = &self.nets;
        let mut i = [0.0; 5];
        off_i(&self.pv, &[x[n[0]], x[n[1]], x[n[2]], x[n[3]], x[self.c]], &mut i);
        out[..4].copy_from_slice(&i[..4]);
    }
    fn readouts(&self, x: &[f64], out: &mut Vec<(&'static str, f64)>) {
        let n = &self.nets;
        let mut i = [0.0; 5];
        off_i(&self.pv, &[x[n[0]], x[n[1]], x[n[2]], x[n[3]], x[self.c]], &mut i);
        out.push(("i_sw", -i[1]));
    }
}

pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
    // pins the model reads but does not drive get a 1 nS leak to the ground pin
    let leak = |d: Box<dyn Device>, pins: &[&str], gnd: &str| -> Box<dyn Device> {
        let ks: Vec<usize> = pins.iter().map(|n| idx(p, n)).collect();
        WithLeaks::wrap(d, p, &ks, idx(p, gnd))
    };
    Ok(match p.kind.as_str() {
        "boostic" => leak(BoostIc::build(p)?, &["FB"], "GND"),
        "charger" => {
            if p.variant.as_deref() == Some("mcp73831") {
                Charger::build(p)?
            } else {
                leak(Charger::build(p)?, &["TEMP", "CE"], "GND")
            }
        }
        "batprot" => leak(Batprot::build(p)?, &["CS", "TD"], "GND"),
        "psu_module" => PsuModule::build(p)?,
        "hbridge2" => {
            if p.variant.as_deref() == Some("pwm_dir") {
                leak(Hbridge2::build(p)?, &["AIN1", "AIN2", "PWMA", "BIN1", "BIN2", "PWMB", "STBY", "VCC"], "GND")
            } else {
                leak(Hbridge2::build(p)?, &["AIN1", "AIN2", "BIN1", "BIN2", "nSLEEP"], "GND")
            }
        }
        "offline" => Offline::build(p)?,
        _ => leak(Stepdrv::build(p)?, &["EN", "MS1", "MS2", "MS3", "RST", "SLP", "STEP", "DIR", "VREF", "1A", "1B", "2A", "2B"], "GND"),
    })
}
