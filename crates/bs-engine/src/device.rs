//! The device interface: everything a model needs to take part in the MNA
//! solve, the transient (states, breakpoints, events) and the UI (pin
//! currents, power, digital traces, diagnostics).
//!
//! # Life cycle
//!
//! 1. **Construction**: `devices::build(part)` creates the model from a
//!    [`Part`] (any number of pins; `nodes[k]` is the net of pin `k`, 0 = ground).
//! 2. **`setup`**: once per topology. The device allocates extra unknowns
//!    (internal nodes, branch currents), matrix entries (handles) and
//!    integration states through [`Setup`]. The engine builds the sparse
//!    pattern from these calls and orders the LU once.
//! 3. **`load`**: every Newton iteration. Stamp the Jacobian and the right
//!    hand side at the current guess `cx.x` ([`LoadCtx`]). Nonlinear devices
//!    limit their junction voltages and set `cx.noncon = true` when they did.
//!    `load` must be a pure function of the guess, time and the *accepted*
//!    internal state: a rejected time step simply calls `load` again with
//!    another `h`, so never change discrete state here.
//! 4. **`event`**: after Newton converged on a candidate step, a device may
//!    report that a discrete event (threshold crossing, clock edge) happened
//!    inside `(t_prev, t]`. The engine then shrinks the step until the event
//!    is located within `EVENT_TOL`, so latches flip at the right instant.
//! 5. **`accept`**: once per accepted time point. Update internal state
//!    (latches, sample-and-hold, script state, fuse blown...). Return `true`
//!    when a discrete state changed: the engine restarts integration with a
//!    small backward-Euler step, as after a breakpoint.
//! 6. **`next_breakpoint`**: exact future times the step must land on (pulse
//!    corners, PWL corners, sample instants, PWM edges, timers). Pull model:
//!    the engine asks every device that returned `true` from
//!    `has_breakpoints` after each accepted step, so rejected steps need no
//!    bookkeeping. Return `f64::INFINITY` when there is none.
//!
//! Digital outputs are never ideal steps: use [`Edge`] (a C1 transition of
//! length `tr` whose start and end are breakpoints) behind an output
//! resistance. Digital/bus values for the logic analyzer are published with
//! `digital()`; per-device problems (script errors, a blown fuse) are
//! returned from `take_diags()` and end up in the `Report`.
//!
//! # Worked example: `pwmgen` (ctrl, out, gnd)
//!
//! An analog PWM modulator: duty = clamp((v_ctrl - lo)/(hi - lo), 0, 1),
//! compared against an internal sawtooth of frequency `freq`. The output is a
//! source of `vhi` behind `rout` with edges of length `tr`.
//!
//! ```ignore
//! struct PwmGen { n: [usize; 3], g: G2 /* out-gnd */, freq: f64, lo: f64, hi: f64,
//!                 vhi: f64, rout: f64, tr: f64, edge: Edge, period_start: f64, duty: f64 }
//!
//! impl Device for PwmGen {
//!     fn setup(&mut self, s: &mut Setup) { self.g = G2::new(s, self.n[1], self.n[2]); }
//!     fn load(&mut self, cx: &mut LoadCtx) {
//!         // Norton source: i = (v_out - v_target)/rout, target follows the edge
//!         let g = 1.0 / self.rout;
//!         self.g.conductance(cx, g);
//!         self.g.current(cx, -g * self.vhi * self.edge.value(cx.t));
//!     }
//!     fn has_breakpoints(&self) -> bool { true }
//!     fn next_breakpoint(&self, t: f64) -> f64 { self.edge.next_breakpoint(t).min(self.next_edge_time(t)) }
//!     fn accept(&mut self, a: &AcceptCtx) -> bool {
//!         // at period start sample the duty, schedule rising and falling edges
//!         if a.t >= self.period_start + 1.0 / self.freq - 1e-15 { ... self.edge.go(a.t, 1.0, self.tr); return true; }
//!         if a.t >= self.period_start + self.duty / self.freq - 1e-15 { self.edge.go(a.t, 0.0, self.tr); return true; }
//!         false
//!     }
//!     fn digital(&self, out: &mut Vec<DigitalValue>) { out.push(DigitalValue::bit("out", self.edge.target > 0.5)); }
//!     fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) { /* out pin: (v_out - target)/rout */ }
//! }
//! ```
//!
//! The real implementation lives in `devices/mixed.rs`.

use crate::circuit::Part;
use crate::diag::Diag;
use crate::engine::{AcceptCtx, LoadCtx, Setup, States};

/// One digital value for the logic analyzer (bit or bus).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct DigitalValue {
    pub name: String,
    /// 1 for a bit, else bus width.
    pub width: u8,
    pub value: u64,
}

impl DigitalValue {
    /// `value` meaning unknown / high impedance (X / Z); bs-wasm turns it into NaN.
    pub const UNKNOWN: u64 = u64::MAX;
    pub fn bit(name: &str, v: bool) -> DigitalValue {
        DigitalValue { name: name.to_string(), width: 1, value: v as u64 }
    }
    pub fn bus(name: &str, width: u8, v: u64) -> DigitalValue {
        DigitalValue { name: name.to_string(), width, value: v }
    }
}

pub trait Device: Send {
    /// Allocate unknowns, matrix entries and states.
    fn setup(&mut self, s: &mut Setup);

    /// Stamp Jacobian and rhs at the guess `cx.x`.
    fn load(&mut self, cx: &mut LoadCtx);

    /// Extra convergence test after a Newton solve (default: none).
    fn converged(&self, _x: &[f64]) -> bool {
        true
    }

    /// Discrete event inside the step just solved? (see module docs)
    fn event(&self, _a: &AcceptCtx) -> bool {
        false
    }

    /// Accepted time point: update internal state. `true` = discrete change.
    fn accept(&mut self, _a: &AcceptCtx) -> bool {
        false
    }

    /// Does this device ever have breakpoints?
    fn has_breakpoints(&self) -> bool {
        false
    }

    /// First breakpoint strictly after `t` (or INFINITY).
    fn next_breakpoint(&self, _t: f64) -> f64 {
        f64::INFINITY
    }

    /// Largest step this device tolerates (e.g. sine period / 20).
    fn max_step(&self) -> f64 {
        f64::INFINITY
    }

    /// Does this device have a dynamic step limit (`step_limit`)?
    fn has_step_limit(&self) -> bool {
        false
    }

    /// Largest next step from the accepted point `t`, asked before every step: a limit that
    /// holds only while something happens (a transmission line while waves travel).
    fn step_limit(&self, _t: f64) -> f64 {
        f64::INFINITY
    }

    /// Currents into each pin at solution `x` (one entry per pin).
    fn pin_currents(&self, x: &[f64], st: &States, out: &mut [f64]);

    /// Extra UI value: LED brightness 0..1, switch state, regulator target...
    fn ui_state(&self, _x: &[f64]) -> f64 {
        0.0
    }

    /// Re-read parameters from the part. Ok(true) = applied in place,
    /// Ok(false) = the topology changes, rebuild needed.
    fn update(&mut self, _part: &Part) -> Result<bool, Diag> {
        Ok(false)
    }

    /// The junction temperature in deg C of a self-heating part, set directly: the same state `update` reaches with the
    /// part's `temp` key set to it (the model's temperature-adjusted values redone), without reading the part again.
    /// false = not supported here or a structural change (the caller then goes through `update`).
    fn set_temp(&mut self, _tc: f64) -> bool {
        false
    }

    /// A part's value changed in place (`update` returned true) while running: the integration states whose stored
    /// charge or flux must follow it, at the accepted solution `x` (`Keep`). A capacitor keeps its voltage and an
    /// inductor keeps its current when C or L is edited, because the stored charge q = C v or flux L i moves with the
    /// value (the history, not the present guess, is what the next step integrates from). Default: nothing to scale.
    fn keep_on_update(&self, _old: &Part, _new: &Part, _x: &[f64]) -> Vec<Keep> {
        Vec::new()
    }

    /// A part's value changed in place while running (after `keep_on_update`), at accepted time `t`: a periodic source whose
    /// frequency (or period) was edited goes on from where it is in its cycle instead of jumping to the phase the new
    /// frequency has at this time. Default: nothing.
    fn keep_phase(&mut self, _old: &Part, _new: &Part, _t: f64) {}

    /// The stored charges or fluxes that are not simply proportional to an edited value, at solution `x`, as
    /// `(state, value)` in a fixed order. The engine reads them before and after an in-place `update` and shifts each state's
    /// history by the difference (transformer fluxes, junction charges), so the voltages and currents stay where they were.
    fn charges(&self, _x: &[f64]) -> Vec<(usize, f64)> {
        Vec::new()
    }

    /// Branch unknown of a voltage-like source (for AC and DC sweep).
    fn branch(&self) -> Option<usize> {
        None
    }

    /// Change the swept DC value (dc_sweep). Returns false if not a source.
    fn set_dc(&mut self, _v: f64) -> bool {
        false
    }

    /// Digital values for the logic analyzer.
    fn digital(&self, _out: &mut Vec<DigitalValue>) {}

    /// Named live readouts for the UI (`Frame.extra`): temperature, latch
    /// state, rpm, position... Push `(name, value)` pairs in a fixed order.
    /// The engine asks once at load for the names (slots are fixed per part
    /// from then on) and every frame for the values; no allocation needed.
    fn readouts(&self, _x: &[f64], _out: &mut Vec<(&'static str, f64)>) {}

    /// Problems found while running (script errors, fuse blown...).
    fn take_diags(&mut self) -> Vec<Diag> {
        Vec::new()
    }

    /// Console lines written by the device (script `log()`), drained by the engine.
    fn take_log(&mut self) -> Vec<String> {
        Vec::new()
    }

    /// Text typed into the Console for this part (a USB-UART bridge sends it out on TXD).
    /// false = the part takes no text.
    fn text_in(&mut self, _s: &str) -> bool {
        false
    }

    /// Program debugger (the `mcu` part, `Live::debug`): a command (`{"op": "bp" | "pause" | "step" | "cont" |
    /// "state" | "off", ...}`) at the accepted solution `x`. Returns the debugger state and whether a resumed program
    /// changed a pin (a discrete change at the present time). None: the part has no program to debug.
    fn debug(&mut self, _cmd: &serde_json::Value, _x: &[f64]) -> Option<(serde_json::Value, bool)> {
        None
    }

    /// The program stopped at a breakpoint or a step (`debug`): the live view stops advancing.
    fn debug_halted(&self) -> bool {
        false
    }

    /// Internal discrete state for `Live::edit` (latches etc.).
    fn save(&self) -> Vec<f64> {
        Vec::new()
    }
    fn restore(&mut self, _s: &[f64]) {}

    /// Opaque state that `save` cannot express as numbers (script state,
    /// timers): moved from the old device to the new one by `Live::edit`
    /// when a part keeps its id and type. Default: nothing to move.
    fn take_state(&mut self) -> Option<Box<dyn std::any::Any>> {
        None
    }
    fn give_state(&mut self, _s: Box<dyn std::any::Any>) {}

    /// Exact small-signal stamp for AC, for devices whose frequency response is
    /// not G + jwC (transmission lines). `m` holds G + jwC of the whole circuit,
    /// built from `load` at the operating point; the device subtracts its own
    /// transient contribution and adds its exact complex one. Default: nothing.
    fn ac_load(&self, _w: f64, _m: &mut [crate::num::C64]) {}

    /// The `ac_load` stamp is a first-order lag (a regulator's PSRR input average), not a delay: the pole-zero analysis
    /// takes the device's G + sC (the response with the lag held) instead of refusing it as a transmission line.
    fn ac_load_lag(&self) -> bool {
        false
    }

    /// Noise generators at the operating point `x` (noise analysis, `crate::noise`): thermal, shot and flicker sources
    /// as ngspice's `*noi.c` of the same model lists them. Default: noiseless (ideal sources, capacitors, blocks).
    fn noise(&self, _x: &[f64], _out: &mut Vec<crate::noise::NoiseSrc>) {}
}

/// Smooth digital transition: value goes from `from` to `target` over `tr`
/// starting at `t0` (C1 smoothstep). Start and end are breakpoints.
#[derive(Clone, Copy, Debug)]
pub struct Edge {
    pub from: f64,
    pub target: f64,
    pub t0: f64,
    pub tr: f64,
}

impl Edge {
    pub fn new(v: f64, tr: f64) -> Edge {
        Edge { from: v, target: v, t0: -1.0, tr: tr.max(1e-12) }
    }
    pub fn value(&self, t: f64) -> f64 {
        if t <= self.t0 {
            self.from
        } else if t >= self.t0 + self.tr {
            self.target
        } else {
            let s = crate::num::smoothstep((t - self.t0) / self.tr);
            self.from + (self.target - self.from) * s
        }
    }
    /// Start a transition to `v` at time `t` (continuous from the present value).
    pub fn go(&mut self, t: f64, v: f64) {
        if v == self.target {
            return;
        }
        self.from = self.value(t);
        self.target = v;
        self.t0 = t;
    }
    /// Start a transition to `v` that begins `delay` after `t`.
    pub fn go_delayed(&mut self, t: f64, delay: f64, v: f64) {
        if v == self.target && !self.moving(t) {
            return;
        }
        self.from = self.value(t);
        self.target = v;
        self.t0 = t + delay.max(0.0);
    }
    pub fn next_breakpoint(&self, t: f64) -> f64 {
        if t < self.t0 - 1e-18 {
            self.t0
        } else if t < self.t0 + self.tr - 1e-18 {
            self.t0 + self.tr
        } else {
            f64::INFINITY
        }
    }
    pub fn moving(&self, t: f64) -> bool {
        t < self.t0 + self.tr
    }
    /// `save` helper: push (from, target, t0).
    pub fn save_into(&self, v: &mut Vec<f64>) {
        v.extend([self.from, self.target, self.t0]);
    }
    /// `restore` helper: the edge saved at `s[k..k + 3]`, keeping this edge's `tr`.
    pub fn restored(&self, s: &[f64], k: usize) -> Edge {
        match s.get(k..k + 3) {
            Some(&[from, target, t0]) => Edge { from, target, t0, tr: self.tr },
            _ => *self,
        }
    }
}

/// Two-terminal conductance stamp with precomputed handles.
#[derive(Clone, Copy, Debug, Default)]
pub struct G2 {
    pub a: usize,
    pub b: usize,
    aa: usize,
    bb: usize,
    ab: usize,
    ba: usize,
}

impl G2 {
    /// Both ends on one net carry nothing: such a stamp goes to the unused entry 0. Added to and taken from one matrix entry
    /// it left the round-off of `g` behind, and a 10 uohm tie (1e5 S) put the picofarads beside it up to 60 % off in AC.
    pub fn new(s: &mut Setup, a: usize, b: usize) -> G2 {
        if a == b {
            s.entry(a, a);
            return G2 { a, b, ..G2::default() };
        }
        G2 { a, b, aa: s.entry(a, a), bb: s.entry(b, b), ab: s.entry(a, b), ba: s.entry(b, a) }
    }
    #[inline]
    pub fn conductance(&self, cx: &mut LoadCtx, g: f64) {
        cx.m[self.aa] += g;
        cx.m[self.bb] += g;
        cx.m[self.ab] -= g;
        cx.m[self.ba] -= g;
    }
    /// Current `i` flowing from a through the device to b (into pin a).
    #[inline]
    pub fn current(&self, cx: &mut LoadCtx, i: f64) {
        cx.rhs[self.a] -= i;
        cx.rhs[self.b] += i;
    }
    #[inline]
    pub fn v(&self, x: &[f64]) -> f64 {
        x[self.a] - x[self.b]
    }
}

/// Voltage-controlled current stamp: current gm*(v(c) - v(d)) from a to b.
#[derive(Clone, Copy, Debug, Default)]
pub struct Vccs {
    ac: usize,
    ad: usize,
    bc: usize,
    bd: usize,
}

impl Vccs {
    pub fn new(s: &mut Setup, a: usize, b: usize, c: usize, d: usize) -> Vccs {
        Vccs { ac: s.entry(a, c), ad: s.entry(a, d), bc: s.entry(b, c), bd: s.entry(b, d) }
    }
    #[inline]
    pub fn stamp(&self, cx: &mut LoadCtx, gm: f64) {
        cx.m[self.ac] += gm;
        cx.m[self.ad] -= gm;
        cx.m[self.bc] -= gm;
        cx.m[self.bd] += gm;
    }
}

/// How a stored charge or flux follows an edited value (`Device::keep_on_update`).
#[derive(Clone, Copy, Debug)]
pub enum Keep {
    /// Linear in the value (q = C v, flux = L i): the whole history of state `.0` is multiplied by `.1` (new / old).
    Scale(usize, f64),
    /// Not linear in the value (a junction's depletion charge): the history of state `.0` moves by `.1`, the charge the
    /// new value holds at the present solution minus what the old one held.
    Shift(usize, f64),
}

/// Linear capacitor between two nodes, integrated through a state.
#[derive(Clone, Copy, Debug, Default)]
pub struct Cap2 {
    pub g: G2,
    pub st: usize,
}

impl Cap2 {
    pub fn new(s: &mut Setup, a: usize, b: usize) -> Cap2 {
        Cap2 { g: G2::new(s, a, b), st: s.state_charge() }
    }
    #[inline]
    pub fn load(&self, cx: &mut LoadCtx, c: f64) {
        let v = self.g.v(cx.x);
        let (cq, ag0) = cx.integrate(self.st, c * v);
        if ag0 != 0.0 {
            let geq = ag0 * c;
            self.g.conductance(cx, geq);
            self.g.current(cx, cq - geq * v);
        }
    }
    /// Current into pin a.
    pub fn current(&self, st: &States) -> f64 {
        st.cq(self.st)
    }
}

/// N-node nonlinear block with a forward-difference Jacobian. For
/// behavioural models: give a function computing the current into the
/// device at each node from the node voltages.
#[derive(Clone, Debug, Default)]
pub struct FdBlock {
    pub nodes: Vec<usize>,
    h: Vec<usize>,
    v: Vec<f64>,
    i0: Vec<f64>,
    i1: Vec<f64>,
    jv: Vec<f64>,
    /// the exact Jacobian of `load_exact` (n x n)
    je: Vec<f64>,
}

impl FdBlock {
    pub fn new(s: &mut Setup, nodes: &[usize]) -> FdBlock {
        let n = nodes.len();
        let mut h = Vec::with_capacity(n * n);
        for &r in nodes {
            for &c in nodes {
                h.push(s.entry(r, c));
            }
        }
        FdBlock { nodes: nodes.to_vec(), h, v: vec![0.0; n], i0: vec![0.0; n], i1: vec![0.0; n], jv: vec![0.0; n], je: Vec::new() }
    }
    pub fn voltages(&self, x: &[f64]) -> Vec<f64> {
        self.nodes.iter().map(|&k| x[k]).collect()
    }
    /// Stamp the linearization of `f` at the guess.
    pub fn load<F: FnMut(&[f64], &mut [f64])>(&mut self, cx: &mut LoadCtx, mut f: F) {
        let n = self.nodes.len();
        for (k, &node) in self.nodes.iter().enumerate() {
            self.v[k] = cx.x[node];
        }
        for x in self.i0.iter_mut() {
            *x = 0.0;
        }
        f(&self.v, &mut self.i0);
        // rhs part: -(I0 - J v)
        for x in self.jv.iter_mut() {
            *x = 0.0;
        }
        for c in 0..n {
            if self.nodes[c] == 0 {
                continue;
            }
            let vc = self.v[c];
            let d = 1e-6 * vc.abs().max(1.0);
            self.v[c] = vc + d;
            for x in self.i1.iter_mut() {
                *x = 0.0;
            }
            f(&self.v, &mut self.i1);
            self.v[c] = vc;
            for r in 0..n {
                let j = (self.i1[r] - self.i0[r]) / d;
                if j != 0.0 {
                    cx.m[self.h[r * n + c]] += j;
                    self.jv[r] += j * vc;
                }
            }
        }
        for r in 0..n {
            cx.rhs[self.nodes[r]] -= self.i0[r] - self.jv[r];
        }
    }
    /// As `load`, with the exact Jacobian `jac(v, j)` (row-major n x n, j zero on entry) standing in for every
    /// forward-difference entry that misses it by more than 1e-3 of the larger of the two (plus 1e-8 for the
    /// difference's round-off). A step of 1e-6 V through a gain of millions moves a target past its smooth clamp or
    /// its slew tanh (the rg inamp: rf / rbuf = 2.47e6, a 6 V jump for a 2.5 V input): the difference quotient there
    /// is no derivative, Newton converged linearly and stopped on its step test mV from the solution (beta hunt
    /// HM1-2). Where the difference is right the stamps are those of `load`, bit for bit.
    pub fn load_exact<F: FnMut(&[f64], &mut [f64]), J: FnOnce(&[f64], &mut [f64])>(&mut self, cx: &mut LoadCtx, mut f: F, jac: J) {
        let n = self.nodes.len();
        for (k, &node) in self.nodes.iter().enumerate() {
            self.v[k] = cx.x[node];
        }
        for x in self.i0.iter_mut() {
            *x = 0.0;
        }
        f(&self.v, &mut self.i0);
        self.je.clear();
        self.je.resize(n * n, 0.0);
        jac(&self.v, &mut self.je);
        for x in self.jv.iter_mut() {
            *x = 0.0;
        }
        for c in 0..n {
            if self.nodes[c] == 0 {
                continue;
            }
            let vc = self.v[c];
            let d = 1e-6 * vc.abs().max(1.0);
            self.v[c] = vc + d;
            for x in self.i1.iter_mut() {
                *x = 0.0;
            }
            f(&self.v, &mut self.i1);
            self.v[c] = vc;
            for r in 0..n {
                let mut j = (self.i1[r] - self.i0[r]) / d;
                let e = self.je[r * n + c];
                if (j - e).abs() > 1e-3 * j.abs().max(e.abs()) + 1e-8 {
                    j = e;
                }
                if j != 0.0 {
                    cx.m[self.h[r * n + c]] += j;
                    self.jv[r] += j * vc;
                }
            }
        }
        for r in 0..n {
            cx.rhs[self.nodes[r]] -= self.i0[r] - self.jv[r];
        }
    }
}
