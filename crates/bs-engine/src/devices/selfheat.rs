//! Junction self-heating: Tj = Ta + P Rth, with a thermal time constant Rth Cth.
//!
//! A part of `HEATED` kinds that sets a thermal resistance heats itself: the power it dissipates raises its junction
//! temperature, and the temperature-dependent parameters of its model (saturation current, mobility, threshold, ...)
//! follow `Tj`. Without a thermal resistance the part is not wrapped at all, so every result stays exactly as it was.
//!
//! Keys (all optional, off without a resistance):
//!
//! | key | unit | meaning |
//! |---|---|---|
//! | `rth_ja` | K/W | junction to ambient |
//! | `rth_jc`, `rth_ca` | K/W | junction to case, case to ambient (heatsink): the sum is used when `rth_ja` is absent |
//! | `cth` | J/K | thermal capacitance of the junction (0 = none: Tj follows the power at once) |
//! | `tamb` | deg C | ambient (default: the part's `temp`, else 27) |
//!
//! The model is the single-pole network every datasheet quotes: dTj/dt = (P - (Tj - Ta)/Rth) / Cth, P = the sum of
//! V * I into the pins. In an operating point (and in a transient without `cth`) Tj is the fixed point Ta + P(Tj) Rth,
//! found inside the Newton iteration (the solution only counts as converged when Tj no longer moves by more than 2 mK).
//! In a transient with `cth` the temperature is a state: each step is the trapezoid rule of the thermal equation, taken
//! inside the Newton iteration with the power of the guess, so heating and the model's response converge together. The
//! model sees `temp` = Tj (deg C).
//! Live readouts: `tj` (deg C) and `p_diss` (W).

use crate::circuit::Part;
use crate::device::{Device, DigitalValue, Keep};
use crate::diag::Diag;
use crate::engine::{AcceptCtx, LoadCtx, Mode, Setup, StKind, States};

/// Part kinds whose `update` takes a new `temp` in place.
pub const HEATED: &[&str] = &["diode", "led", "npn", "pnp", "nmos", "pmos", "njf", "pjf", "igbt", "reg", "ldo", "vref", "opamp"];
/// The junction never goes above this (deg C): a part past it is destroyed in practice; the clamp keeps Newton finite.
const TJ_MAX: f64 = 400.0;
/// Newton counts as converged when Tj moves less than this (K).
const TJ_TOL: f64 = 0.002;
/// The most Tj moves in one Newton iteration (K).
const TJ_STEP: f64 = 10.0;

/// Take the junction temperature straight into the model (`Device::set_temp`). Off only in the test that runs a
/// circuit both ways and compares every bit (tests/selfheat_direct_temp.rs).
static DIRECT_TEMP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

#[doc(hidden)]
pub fn set_direct_temp(on: bool) {
    DIRECT_TEMP.store(on, std::sync::atomic::Ordering::Relaxed);
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Thermal {
    rth: f64,
    cth: f64,
    ta: f64,
}

fn read(p: &Part) -> Option<Thermal> {
    if !HEATED.contains(&p.kind.as_str()) {
        return None;
    }
    let ja = p.num("rth_ja", 0.0);
    let rth = if ja > 0.0 { ja } else { p.num("rth_jc", 0.0).max(0.0) + p.num("rth_ca", 0.0).max(0.0) };
    if rth <= 0.0 || !rth.is_finite() {
        return None;
    }
    // the ambient is the device temperature the part has without self-heating: 25 C for the IC blocks (their `temp` /
    // `tnom` default, datasheet convention), 27 C for the SPICE semiconductors; a vanishing Rth then gives the cold part
    let dflt = if matches!(p.kind.as_str(), "reg" | "ldo" | "vref" | "opamp") { 25.0 } else { 27.0 };
    let ta = if p.has("tamb") { p.num("tamb", dflt) } else { p.num("temp", dflt) };
    Some(Thermal { rth, cth: p.num("cth", 0.0).max(0.0), ta })
}

/// Does this part self-heat? (A loss model works its junction temperature out itself, from losses its pins do not show.)
pub fn wants(p: &Part) -> bool {
    read(p).is_some() && !super::loss::wants(p)
}

/// `(rth K/W, cth J/K, ambient deg C)` of a part that self-heats.
pub fn thermal(p: &Part) -> Option<(f64, f64, f64)> {
    read(p).map(|t| (t.rth, t.cth, t.ta))
}

/// The part as its model sees it at junction temperature `tj`.
fn at_temp(p: &Part, tj: f64) -> Part {
    let mut q = p.clone();
    q.p.insert("temp".into(), serde_json::json!(tj));
    q
}

/// Build the self-heating device of `p` (`wants(p)`): `make` builds a plain device from a part.
pub fn wrap(p: &Part, make: impl Fn(&Part) -> Result<Box<dyn Device>, Diag>) -> Result<Box<dyn Device>, Diag> {
    let th = read(p).expect("wants");
    let inner = make(&at_temp(p, th.ta))?;
    Ok(Box::new(SelfHeat { inner, part: p.clone(), th, nets: p.nets.clone(), tj: th.ta, tj_acc: th.ta, p_acc: 0.0, h: 0.0, pending: std::cell::Cell::new(None), zero: States::default() }))
}

struct SelfHeat {
    inner: Box<dyn Device>,
    part: Part,
    th: Thermal,
    nets: Vec<usize>,
    /// Junction temperature the model is currently loaded with (deg C).
    tj: f64,
    /// Temperature and power at the last accepted point.
    tj_acc: f64,
    p_acc: f64,
    /// Step being solved (s), 0 in a quasi-static solve.
    h: f64,
    /// The temperature the next load takes (set by `converged`).
    pending: std::cell::Cell<Option<f64>>,
    /// All-zero integration states: the static power of a Newton guess (a capacitor current stores energy, it does not heat).
    zero: States,
}

impl SelfHeat {
    fn power(&self, x: &[f64]) -> f64 {
        let mut i = vec![0.0; self.nets.len()];
        self.inner.pin_currents(x, &self.zero, &mut i);
        self.nets.iter().zip(&i).map(|(&n, c)| x[n] * c).sum::<f64>()
    }
    /// The temperature for power `p` over the present step: the fixed point Ta + P Rth when Tj is quasi-static, else the
    /// trapezoid step of Cth dT/dt = P - (T - Ta)/Rth from the last accepted point (implicit in the power of the guess, so
    /// the heating and the model's response to it converge together).
    fn tj_for(&self, p: f64) -> f64 {
        let ss = (self.th.ta + p.max(0.0) * self.th.rth).min(TJ_MAX);
        if self.h <= 0.0 || self.th.cth <= 0.0 {
            return ss;
        }
        let (tau, c) = (self.th.rth * self.th.cth, self.th.cth);
        let (th, a) = (0.5 * self.h / tau, 0.5 * self.h / c);
        ((self.tj_acc * (1.0 - th) + a * (p.max(0.0) + self.p_acc) + 2.0 * th * self.th.ta) / (1.0 + th)).min(TJ_MAX)
    }
    fn set_tj(&mut self, tj: f64) {
        if tj == self.tj {
            return;
        }
        // a model that takes the temperature directly skips the rebuild from the part (clone, parameter map, model)
        // (a non-finite temperature goes the old way: a JSON number cannot hold it, `update` reads its default instead)
        if (tj.is_finite() && DIRECT_TEMP.load(std::sync::atomic::Ordering::Relaxed) && self.inner.set_temp(tj)) || self.inner.update(&at_temp(&self.part, tj)).unwrap_or(false) {
            self.tj = tj;
        }
    }
}

impl Device for SelfHeat {
    fn setup(&mut self, s: &mut Setup) {
        self.inner.setup(s);
        let n = s.state_count();
        self.zero = States { q: std::array::from_fn(|_| vec![0.0; n]), c: std::array::from_fn(|_| vec![0.0; n]), kind: vec![StKind::Charge; n], owner: vec![0; n] };
    }
    fn load(&mut self, cx: &mut LoadCtx) {
        self.h = if cx.mode == Mode::Dc { 0.0 } else { cx.h };
        // the temperature moves only between Newton solutions that already agree on the voltages (see `converged`): the
        // power of a wild early iterate would throw Tj around and a stiff model with it
        if let Some(t) = self.pending.take() {
            self.set_tj(t);
        }
        self.inner.load(cx)
    }
    fn converged(&self, x: &[f64]) -> bool {
        if !self.inner.converged(x) {
            return false;
        }
        let t = self.tj_for(self.power(x));
        if (t - self.tj).abs() < TJ_TOL {
            return true;
        }
        // not yet: the next load takes Tj a step towards it (at most TJ_STEP) and Newton goes on
        self.pending.set(Some(self.tj + (t - self.tj).clamp(-TJ_STEP, TJ_STEP)));
        false
    }
    fn event(&self, a: &AcceptCtx) -> bool {
        self.inner.event(a)
    }
    fn accept(&mut self, a: &AcceptCtx) -> bool {
        let ch = self.inner.accept(a);
        let p = self.power(a.x);
        if self.h > 0.0 && self.th.cth > 0.0 && !a.dc {
            // the thermal state is the trapezoid step itself (from the last accepted point with this solution's power), not the
            // model's Tj: `converged` accepts the solution with the model within TJ_TOL of it, and keeping the model's Tj
            // instead dropped that remainder at every step, so a step that heats by less than TJ_TOL never heated at all (W1-14).
            // The solution stays the one found at the model's Tj; the next step's first load takes the model to the new state.
            let t = self.tj_for(p);
            self.tj_acc = t;
            if t != self.tj {
                self.pending.set(Some(t));
            }
        } else {
            // quasi-static (operating point, or no Cth): the solution was found with the present Tj (`converged` had it within
            // TJ_TOL of the fixed point): keep it, since moving it now would leave the solution and the temperature out of step
            // (a stiff regulator's current is hypersensitive to it)
            self.tj_acc = self.tj;
        }
        self.p_acc = p;
        ch
    }
    fn has_breakpoints(&self) -> bool {
        self.inner.has_breakpoints()
    }
    fn next_breakpoint(&self, t: f64) -> f64 {
        self.inner.next_breakpoint(t)
    }
    fn max_step(&self) -> f64 {
        self.inner.max_step()
    }
    fn has_step_limit(&self) -> bool {
        self.inner.has_step_limit()
    }
    fn step_limit(&self, t: f64) -> f64 {
        self.inner.step_limit(t)
    }
    fn pin_currents(&self, x: &[f64], st: &States, out: &mut [f64]) {
        self.inner.pin_currents(x, st, out)
    }
    fn ui_state(&self, x: &[f64]) -> f64 {
        self.inner.ui_state(x)
    }
    fn update(&mut self, p: &Part) -> Result<bool, Diag> {
        let Some(th) = read(p) else { return Ok(false) };
        self.th = th;
        self.part = p.clone();
        self.inner.update(&at_temp(p, self.tj))
    }
    fn keep_on_update(&self, old: &Part, new: &Part, x: &[f64]) -> Vec<Keep> {
        self.inner.keep_on_update(&at_temp(old, self.tj), &at_temp(new, self.tj), x)
    }
    fn charges(&self, x: &[f64]) -> Vec<(usize, f64)> {
        self.inner.charges(x)
    }
    fn branch(&self) -> Option<usize> {
        self.inner.branch()
    }
    fn noise(&self, x: &[f64], out: &mut Vec<crate::noise::NoiseSrc>) {
        self.inner.noise(x, out)
    }
    fn ac_load(&self, w: f64, m: &mut [crate::num::C64]) {
        self.inner.ac_load(w, m)
    }
    fn ac_load_lag(&self) -> bool {
        self.inner.ac_load_lag()
    }
    fn set_dc(&mut self, v: f64) -> bool {
        self.inner.set_dc(v)
    }
    fn digital(&self, out: &mut Vec<DigitalValue>) {
        self.inner.digital(out)
    }
    fn readouts(&self, x: &[f64], out: &mut Vec<(&'static str, f64)>) {
        self.inner.readouts(x, out);
        out.push(("tj", self.tj));
    }
    fn take_diags(&mut self) -> Vec<Diag> {
        self.inner.take_diags()
    }
    fn take_log(&mut self) -> Vec<String> {
        self.inner.take_log()
    }
    fn save(&self) -> Vec<f64> {
        let mut v = self.inner.save();
        // the thermal state of the last accepted point (with Cth it can be up to TJ_TOL ahead of the model's Tj, W1-14)
        v.push(self.tj_acc);
        v
    }
    fn restore(&mut self, s: &[f64]) {
        if let Some((&tj, rest)) = s.split_last() {
            self.inner.restore(rest);
            self.set_tj(tj);
            self.tj_acc = self.tj;
        }
    }
    fn take_state(&mut self) -> Option<Box<dyn std::any::Any>> {
        self.inner.take_state()
    }
    fn give_state(&mut self, s: Box<dyn std::any::Any>) {
        self.inner.give_state(s)
    }
}
