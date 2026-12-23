//! `ssr`: solid-state relay (DEVICES_EXT A3) and the shared triac output
//! (also used by `opto` triac / triac_zc).
//!
//! Input: LED (n 2, `is` fitted so V(10 mA) = vf) between in+ and in-. The
//! output command follows the LED current with hysteresis (on at `if_on`,
//! off below `if_off`, crossings located as events) after `t_on` / `t_off`.
//! - `dc`: MOSFET out1 (drain) -> out2 (source), ron / roff, body diode
//!   out2 -> out1 (is 1e-12, n 1.3).
//! - `photomos`: ron / roff in both polarities.
//! - `ac`: triac; fires only while |v_out| < vzc (zero cross), then conducts
//!   with drop vtm + ron in both polarities until |i| < ih and the command
//!   is off. A DC load therefore never turns an AC SSR off (as in reality).

use crate::math::CrMath as _;
use super::common::*;
use crate::checks::DcInfo;
use crate::circuit::Part;
use crate::device::{Device, DigitalValue, Edge, G2};
use crate::diag::Diag;
use crate::engine::{AcceptCtx, LoadCtx, Setup, States};
use crate::num::softplus;

pub const VARIANTS: &[&str] = &["dc", "ac", "photomos"];
const PINS: &[&str] = &["in+", "in-", "out1", "out2"];

pub fn pin_names(kind: &str, _variant: Option<&str>) -> Option<&'static [&'static str]> {
    (kind == "ssr").then_some(PINS)
}

pub fn pin_counts(kind: &str, _variant: Option<&str>) -> Option<&'static [usize]> {
    (kind == "ssr").then_some(&[4])
}

pub fn specs(kind: &str) -> Option<Vec<Spec>> {
    (kind == "ssr").then(|| {
        vec![
            gt0("if_on"),
            gt0("ron"),
            gt0("vf"),
            gt0("if_off"),
            ge0("t_on"),
            ge0("t_off"),
            ge0("vtm"),
            gt0("ih"),
            ge0("vzc"),
            gt0("roff"),
            gt0("imax"),
        ]
    })
}

pub fn check_part(p: &Part, out: &mut Vec<Diag>) {
    if let Some(v) = p.variant.as_deref() {
        if !VARIANTS.contains(&v) {
            out.push(variant_err(p, VARIANTS));
            return;
        }
    }
    let if_on = p.num("if_on", 5e-3);
    let if_off = p.num("if_off", 0.4 * if_on);
    if if_on > 0.0 && if_off > 0.0 {
        order_check(p, "if_off", if_off, "if_on", if_on, out);
    }
}

pub fn dc_info(_p: &Part) -> DcInfo {
    DcInfo { groups: vec![vec![0, 1], vec![2, 3]], vbranches: vec![], ibranches: vec![], optional: vec![] }
}

// --------------------------------------------------------------- triac core

/// Bidirectional thyristor output between nodes a (MT2) and b (MT1):
/// i = v / roff + w(s) f(v) with f(v) = (sp(v - vtm) - sp(-v - vtm)) / ron
/// (sp = smooth relu, 20 mV corner) and w(s) = (ron/roff)^(1 - s): the
/// on/off blend moves log-linearly over `T_EDGE`.
#[derive(Clone, Debug)]
pub struct Triac {
    na: usize,
    nb: usize,
    pub g2: G2,
    pub edge: Edge,
    pub ron: f64,
    pub roff: f64,
    pub vtm: f64,
    pub ih: f64,
    /// Holding current of the direction b -> a.
    pub ih_neg: f64,
    /// Zero-cross window: fires only while |v| < vzc.
    pub vzc: Option<f64>,
    /// Conducts only a -> b (open-collector use).
    pub unidirectional: bool,
    lratio: f64,
    t_acc: f64,
    /// current at the last accepted point (the holding test's reference, see `passed_zero`)
    i_acc: f64,
}

const W0: f64 = 0.02;

fn srelu(x: f64) -> (f64, f64) {
    (W0 * softplus(x / W0), crate::num::sigmoid(x / W0))
}

impl Triac {
    pub fn new(a: usize, b: usize, ron: f64, roff: f64, vtm: f64, ih: f64, vzc: Option<f64>) -> Triac {
        Triac { na: a, nb: b, g2: G2::default(), edge: Edge::new(0.0, T_EDGE), ron, roff, vtm, ih, ih_neg: ih, vzc, unidirectional: false, lratio: (ron / roff).cr_ln(), t_acc: 0.0, i_acc: 0.0 }
    }
    pub fn setup(&mut self, s: &mut Setup) {
        self.g2 = G2::new(s, self.na, self.nb);
    }
    fn iv(&self, v: f64, t: f64) -> (f64, f64) {
        let s = self.edge.value(t);
        let w = ((1.0 - s) * self.lratio).cr_exp();
        let (p, dp) = srelu(v - self.vtm);
        let (n, dn) = if self.unidirectional { (0.0, 0.0) } else { srelu(-v - self.vtm) };
        let f = (p - n) / self.ron;
        let df = (dp + dn) / self.ron;
        (v / self.roff + w * f, 1.0 / self.roff + w * df)
    }
    pub fn load(&self, cx: &mut LoadCtx) {
        let v = self.g2.v(cx.x);
        let (i, g) = self.iv(v, cx.t);
        self.g2.conductance(cx, g);
        self.g2.current(cx, i - g * v);
    }
    pub fn current(&self, x: &[f64]) -> f64 {
        self.iv(self.g2.v(x), self.t_acc).0
    }
    pub fn current_at(&self, x: &[f64], t: f64) -> f64 {
        self.iv(self.g2.v(x), t).0
    }
    pub fn on(&self) -> bool {
        self.edge.target > 0.5
    }
    /// `save` helper: conduction state (a rebuilt triac must stay latched).
    pub fn save_into(&self, v: &mut Vec<f64>) {
        self.edge.save_into(v);
    }
    pub fn restore_from(&mut self, s: &[f64], k: usize) {
        self.edge = self.edge.restored(s, k);
    }
    fn can_fire(&self, x: &[f64]) -> bool {
        self.vzc.is_none_or(|z| self.g2.v(x).abs() < z)
    }
    fn below_holding(&self, i: f64) -> bool {
        i.abs() < if i < 0.0 { self.ih_neg } else { self.ih }
    }
    /// The current has changed sign since the last accepted point: it went through zero, so below the holding current,
    /// on the way. A step longer than the holding window around a zero crossing (6 A peak at 50 Hz and ih 15 mA: 16 us)
    /// went from +0.2 A to -0.2 A without a point below ih, and a triac whose gate no longer held it (the blocked fourth
    /// quadrant) stayed on through the next half cycle at a 100 us step and went off at 20 us (examples agent
    /// repro_triac_step.bsc).
    fn passed_zero(&self, i: f64) -> bool {
        i * self.i_acc < 0.0
    }
    /// A discrete change is due at solution x with trigger `cmd`.
    pub fn event(&self, x: &[f64], t: f64, cmd: bool) -> bool {
        if self.on() {
            // a firing completes its turn-on before the holding current is judged
            let i = self.current_at(x, t);
            !cmd && !self.edge.moving(t) && (self.below_holding(i) || self.passed_zero(i))
        } else {
            cmd && self.can_fire(x)
        }
    }
    /// Update at an accepted point. True = state changed.
    pub fn accept(&mut self, x: &[f64], t: f64, cmd: bool, dc: bool) -> bool {
        let fire = !self.on() && cmd && (dc || self.can_fire(x));
        let i = self.current_at(x, t);
        let quench = self.on() && !cmd && (dc || (!self.edge.moving(t) && (self.below_holding(i) || self.passed_zero(i))));
        self.t_acc = t;
        self.i_acc = if dc { 0.0 } else { i };
        if fire || quench {
            let v = if fire { 1.0 } else { 0.0 };
            if dc {
                self.edge = Edge { from: v, target: v, t0: -1.0, tr: self.edge.tr };
            } else {
                self.edge.go(t, v);
            }
            return true;
        }
        false
    }
    pub fn next_breakpoint(&self, t: f64) -> f64 {
        self.edge.next_breakpoint(t)
    }
    pub fn set_now(&mut self, on: bool) {
        let v = if on { 1.0 } else { 0.0 };
        self.edge = Edge { from: v, target: v, t0: -1.0, tr: self.edge.tr };
    }
}

// --------------------------------------------------------- LED command logic

/// LED input with hysteresis and turn-on / turn-off delays.
#[derive(Clone, Debug)]
pub struct LedCmd {
    pub led: Led,
    pub if_on: f64,
    pub if_off: f64,
    pub t_on: f64,
    pub t_off: f64,
    /// LED current above threshold (hysteretic).
    pub lit: bool,
    /// Output command after the delay.
    pub cmd: bool,
    pend: Option<(f64, bool)>,
}

impl LedCmd {
    pub fn new(led: Led, if_on: f64, if_off: f64, t_on: f64, t_off: f64) -> LedCmd {
        LedCmd { led, if_on, if_off, t_on, t_off, lit: false, cmd: false, pend: None }
    }
    /// `save` helper: (lit, cmd, pending change time or -1, pending level).
    pub fn save_into(&self, v: &mut Vec<f64>) {
        let (pt, pv) = self.pend.map_or((-1.0, 0.0), |(t, c)| (t, c as u8 as f64));
        v.extend([self.lit as u8 as f64, self.cmd as u8 as f64, pt, pv]);
    }
    pub fn restore_from(&mut self, s: &[f64], k: usize) {
        if let Some(&[lit, cmd, pt, pv]) = s.get(k..k + 4) {
            self.lit = lit != 0.0;
            self.cmd = cmd != 0.0;
            self.pend = (pt >= 0.0).then_some((pt, pv != 0.0));
        }
    }
    fn class(&self, i: f64) -> bool {
        if self.lit {
            i >= self.if_off
        } else {
            i >= self.if_on
        }
    }
    pub fn event(&self, x: &[f64]) -> bool {
        self.class(self.led.current(x)) != self.lit
    }
    /// Returns true when `lit` or `cmd` changed.
    pub fn accept(&mut self, x: &[f64], t: f64, dc: bool) -> bool {
        let mut ch = false;
        let l = self.class(self.led.current(x));
        if l != self.lit {
            self.lit = l;
            ch = true;
            if dc {
                self.cmd = l;
                self.pend = None;
            } else if l == self.cmd {
                self.pend = None;
            } else {
                self.pend = Some((t + if l { self.t_on } else { self.t_off }, l));
            }
        }
        if let Some((tp, v)) = self.pend {
            if t >= tp - 1e-15 - tp.abs() * 1e-13 {
                self.cmd = v;
                self.pend = None;
                ch = true;
            }
        }
        ch
    }
    pub fn next_breakpoint(&self, t: f64) -> f64 {
        match self.pend {
            Some((tp, _)) if tp > t => tp,
            _ => f64::INFINITY,
        }
    }
}

// ---------------------------------------------------------------------- ssr

enum Out {
    Mos { c: Contact, body: Led },
    Photo { c: Contact },
    Triac(Triac),
}

pub struct Ssr {
    id: String,
    input: LedCmd,
    out: Out,
    imax: f64,
    warned: bool,
    diags: Vec<Diag>,
}

impl Ssr {
    pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
        let var = p.variant.as_deref();
        if let Some(v) = var {
            if !VARIANTS.contains(&v) {
                return Err(variant_err(p, VARIANTS));
            }
        }
        let n = &p.nets;
        let if_on = p.num("if_on", 5e-3);
        let led = Led::new(n[0], n[1], p.num("vf", 1.2), 10e-3, 2.0);
        let input = LedCmd::new(led, if_on, p.num("if_off", 0.4 * if_on), p.num("t_on", 1e-4), p.num("t_off", 1e-4));
        let ron = p.num("ron", 0.1);
        let out = match var {
            Some("ac") => Out::Triac(Triac::new(
                n[2],
                n[3],
                ron,
                p.num("roff", 1e6),
                p.num("vtm", 1.0),
                p.num("ih", 50e-3),
                Some(p.num("vzc", 15.0)),
            )),
            Some("photomos") => Out::Photo { c: Contact::new(n[2], n[3], ron, p.num("roff", 1e7), T_EDGE, false) },
            _ => Out::Mos { c: Contact::new(n[2], n[3], ron, p.num("roff", 1e7), T_EDGE, false), body: Led::with_is(n[3], n[2], 1e-12, 1.3) },
        };
        Ok(Box::new(Ssr { id: p.id.clone(), input, out, imax: p.num("imax", 2.0), warned: false, diags: Vec::new() }))
    }
    fn out_current(&self, x: &[f64], t: Option<f64>) -> f64 {
        match &self.out {
            Out::Mos { c, body } => t.map_or_else(|| c.current(x), |t| c.current_at(x, t)) - body.current(x),
            Out::Photo { c } => t.map_or_else(|| c.current(x), |t| c.current_at(x, t)),
            Out::Triac(tr) => t.map_or_else(|| tr.current(x), |t| tr.current_at(x, t)),
        }
    }
}

impl Device for Ssr {
    fn setup(&mut self, s: &mut Setup) {
        self.input.led.setup(s);
        match &mut self.out {
            Out::Mos { c, body } => {
                c.setup(s);
                body.setup(s);
            }
            Out::Photo { c } => c.setup(s),
            Out::Triac(t) => t.setup(s),
        }
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        self.input.led.load(cx);
        match &mut self.out {
            Out::Mos { c, body } => {
                c.load(cx);
                body.load(cx);
            }
            Out::Photo { c } => c.load(cx),
            Out::Triac(t) => t.load(cx),
        }
    }
    fn converged(&self, x: &[f64]) -> bool {
        self.input.led.converged(x) && !matches!(&self.out, Out::Mos { body, .. } if !body.converged(x))
    }
    fn event(&self, a: &AcceptCtx) -> bool {
        if a.dc {
            return false;
        }
        self.input.event(a.x) || matches!(&self.out, Out::Triac(t) if t.event(a.x, a.t, self.input.cmd))
    }
    fn accept(&mut self, a: &AcceptCtx) -> bool {
        let t = a.t;
        if !self.warned {
            let i = self.out_current(a.x, Some(t)).abs();
            if i > self.imax {
                self.warned = true;
                self.diags.push(rating(&self.id, "load current", i, "A", "imax", self.imax, t));
            }
        }
        let mut ch = self.input.accept(a.x, t, a.dc);
        let cmd = self.input.cmd;
        match &mut self.out {
            Out::Mos { c, .. } | Out::Photo { c } => {
                if c.closed() != cmd {
                    if a.dc {
                        c.set_now(cmd);
                    } else {
                        c.go(t, cmd, 0.0);
                    }
                    ch = true;
                }
                ch |= c.accept(t);
            }
            Out::Triac(tr) => ch |= tr.accept(a.x, t, cmd, a.dc),
        }
        ch
    }
    fn has_breakpoints(&self) -> bool {
        true
    }
    fn next_breakpoint(&self, t: f64) -> f64 {
        let b = self.input.next_breakpoint(t);
        b.min(match &self.out {
            Out::Mos { c, .. } | Out::Photo { c } => c.next_breakpoint(t),
            Out::Triac(tr) => tr.next_breakpoint(t),
        })
    }
    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        let il = self.input.led.current(x);
        let io = self.out_current(x, None);
        out[0] = il;
        out[1] = -il;
        out[2] = io;
        out[3] = -io;
    }
    fn readouts(&self, x: &[f64], out: &mut Vec<(&'static str, f64)>) {
        out.push(("state", self.ui_state(x)));
    }
    fn ui_state(&self, _x: &[f64]) -> f64 {
        let on = match &self.out {
            Out::Mos { c, .. } | Out::Photo { c } => c.closed(),
            Out::Triac(t) => t.on(),
        };
        on as u8 as f64
    }
    fn digital(&self, out: &mut Vec<DigitalValue>) {
        out.push(DigitalValue::bit("state", self.ui_state(&[]) > 0.5));
    }
    fn take_diags(&mut self) -> Vec<Diag> {
        std::mem::take(&mut self.diags)
    }
    fn save(&self) -> Vec<f64> {
        let mut v = vec![self.warned as u8 as f64];
        self.input.save_into(&mut v);
        match &self.out {
            Out::Mos { c, .. } | Out::Photo { c } => v.push(c.closed() as u8 as f64),
            Out::Triac(t) => t.save_into(&mut v),
        }
        v
    }
    fn restore(&mut self, s: &[f64]) {
        if s.len() < 6 {
            return;
        }
        self.warned = s[0] != 0.0;
        self.input.restore_from(s, 1);
        match &mut self.out {
            Out::Mos { c, .. } | Out::Photo { c } => c.set_now(s[5] != 0.0),
            Out::Triac(t) => t.restore_from(s, 5),
        }
    }
}
