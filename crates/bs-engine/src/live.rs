//! Live transient for the interactive view.

use crate::circuit::{point_key, Circuit};
use crate::diag::{codes, Diag};
use crate::engine::Engine;
use crate::types::{Frame, Report};

/// Default live max step when the circuit gives none (s).
pub const DEFAULT_DT: f64 = 1e-5;
/// Steps per wall millisecond assumed when no clock is available (wasm).
pub const STEPS_PER_MS: f64 = 200.0;
/// Smallest live max step (s): below it one wall-clock frame would not move time at all.
pub const MIN_DT: f64 = 1e-15;

/// Live transient simulation. Call `advance` every UI frame.
pub struct Live {
    circuit: Circuit,
    eng: Engine,
    frame: Frame,
    stopped: Option<Diag>,
    clock: Option<Box<dyn FnMut() -> f64>>,
    steps_per_ms: f64,
    explicit_budget: bool,
    ro_buf: Vec<(&'static str, f64)>,
    sampler: Option<StepSampler>,
    /// Nets on the logic analyzer, thresholded on every step (see LogicWatch).
    logic: Option<LogicWatch>,
    /// A topology edit just replaced the engine and no step has been taken since (its first step may start from a poor
    /// guess: see `advance`).
    fresh_edit: bool,
    /// The convergence doctor may retry a failed step (see `rescue_step`).
    rescue: bool,
    /// Notes the doctor left before the first `advance` (the starting point needed help): handed out with its report.
    notes: Vec<Diag>,
    /// Parts with the program debugger armed (`debug`): `advance` stops after a step in which one of them halted. Empty
    /// (the usual case) costs one length test per step.
    dbg: Vec<usize>,
    /// Parameters moving to a new value over simulated time (`ramp_param`: a slider dragged while running). Empty (the
    /// usual case) costs one length test per step and changes nothing.
    ramps: Vec<Ramp>,
    /// Engine time of the last `ramp_param` call per part parameter: the spacing of a drag's values.
    ramp_seen: Vec<(usize, String, f64)>,
}

/// One parameter on its way from `from` (at `t0`) to `to` (at `t1`), linearly in simulated time.
#[derive(Clone, Debug)]
struct Ramp {
    pi: usize,
    key: String,
    from: f64,
    to: f64,
    t0: f64,
    t1: f64,
    /// the value given to the part last
    last: f64,
    /// the run time from which the next value is given (a ramp moves a part 1024 times at most, see `apply_ramps`)
    next: f64,
}

impl Ramp {
    /// The value at time `t`: exactly `to` from `t1` on.
    fn at(&self, t: f64) -> f64 {
        if !(t < self.t1) || !(self.t1 > self.t0) {
            return self.to;
        }
        let f = ((t - self.t0) / (self.t1 - self.t0)).clamp(0.0, 1.0);
        self.from + (self.to - self.from) * f
    }
}

/// Scope rows taken inside the step loop, so a row costs a few reads instead of a return to the caller and a refresh of
/// every part's frame values. A row is `[t, V(nets)..., I(pin of parts)...]` (a part entry is `index | pin << 24`). Steps shorter than `bin` are folded: per
/// channel the lowest and highest value of the bin become two rows (in the order they came, at the bin's first and last
/// step), so a spike between rows is kept. A step as long as a bin is a row of its own.
#[derive(Default)]
struct StepSampler {
    nets: Vec<i32>,
    parts: Vec<u32>,
    bin: f64,
    n: u32,
    t0: f64,
    now: Vec<f64>,
    lo: Vec<f64>,
    hi: Vec<f64>,
    tlo: Vec<f64>,
    thi: Vec<f64>,
    pin: Vec<f64>,
    ro: Vec<(&'static str, f64)>,
    rows: Vec<f64>,
}

/// Rows waiting to be taken, as floats, before the oldest go (nobody is reading).
/// A slider ramp lasts this many times the gap since the drag's previous value (`ramp_param`).
const RAMP_LEAD: f64 = 2.0;
const SAMPLER_MAX_FLOATS: usize = 1 << 23;

/// Nets added to the logic analyzer: each net's level against its threshold on every engine step, so a channel catches
/// every edge the engine computes, as the device outputs do (thresholding the scope rows missed pulses shorter than a
/// row interval and timed the rest on the row grid). A change is logged at the time the voltage crossed the threshold,
/// on a straight line between the two steps. The log is `[t, channel, level]` triples; level 1, 0 or NaN (unknown).
#[derive(Default)]
struct LogicWatch {
    nets: Vec<i32>,
    thr: Vec<f64>,
    level: Vec<f64>,
    last_v: Vec<f64>,
    last_t: f64,
    log: Vec<f64>,
}

/// Logic edges waiting to be taken, as floats, before the oldest go (nobody is reading).
const LOGIC_MAX_FLOATS: usize = 3 << 20;

impl LogicWatch {
    fn new(nets: &[i32], thr: &[f64], e: &Engine) -> Self {
        let n = nets.len();
        let mut w = LogicWatch { nets: nets.to_vec(), thr: (0..n).map(|k| thr.get(k).copied().unwrap_or(1.65)).collect(), level: vec![f64::NAN; n], last_v: vec![f64::NAN; n], last_t: e.t, log: Vec::new() };
        // the level now, so each channel starts from a known value
        for k in 0..n {
            let v = w.volt(e, k);
            let lv = w.lev(k, v);
            w.log.extend_from_slice(&[e.t, k as f64, lv]);
            w.level[k] = lv;
            w.last_v[k] = v;
        }
        w
    }
    fn volt(&self, e: &Engine, k: usize) -> f64 {
        let n = self.nets[k];
        if n >= 0 { e.x.get(n as usize).copied().unwrap_or(f64::NAN) } else { f64::NAN }
    }
    fn lev(&self, k: usize, v: f64) -> f64 {
        if v.is_finite() { if v > self.thr[k] { 1.0 } else { 0.0 } } else { f64::NAN }
    }
    fn on_step(&mut self, e: &Engine) {
        let t = e.t;
        for k in 0..self.nets.len() {
            let v = self.volt(e, k);
            let lv = self.lev(k, v);
            let was = self.level[k];
            if lv != was && !(lv.is_nan() && was.is_nan()) {
                let (v0, t0, th) = (self.last_v[k], self.last_t, self.thr[k]);
                let tc = if v0.is_finite() && v.is_finite() && v != v0 && t > t0 { (t0 + (th - v0) / (v - v0) * (t - t0)).clamp(t0, t) } else { t };
                if self.log.len() > LOGIC_MAX_FLOATS {
                    self.log.drain(..self.log.len() / 2 / 3 * 3);
                }
                self.log.extend_from_slice(&[tc, k as f64, lv]);
                self.level[k] = lv;
            }
            self.last_v[k] = v;
        }
        self.last_t = t;
    }
}

impl StepSampler {
    fn on_step(&mut self, e: &Engine) {
        let nn = self.nets.len();
        for (k, &n) in self.nets.iter().enumerate() {
            self.now[k] = if n >= 0 { e.x.get(n as usize).copied().unwrap_or(f64::NAN) } else { f64::NAN };
        }
        // each entry is a part index and, in the top 8 bits, the pin whose current is read (0 for most probes), or with
        // READOUT_ENTRY set the slot of one of the part's readouts (a motor's speed)
        for (k, &p) in self.parts.iter().enumerate() {
            self.now[nn + k] = if p & crate::types::READOUT_ENTRY != 0 {
                e.readouts_of((p & (crate::types::READOUT_ENTRY - 1)) as usize, &mut self.ro);
                self.ro.get((p >> 24) as usize).map_or(f64::NAN, |x| x.1)
            } else {
                e.pin_current((p & 0x00FF_FFFF) as usize, (p >> 24) as usize, &mut self.pin)
            };
        }
        let t = e.t;
        if self.rows.len() > SAMPLER_MAX_FLOATS {
            let keep = self.rows.len() / 2 / (1 + self.now.len()) * (1 + self.now.len());
            self.rows.drain(..keep);
        }
        if e.h_last >= self.bin {
            if self.n > 0 {
                self.flush();
            }
            self.rows.push(t);
            self.rows.extend_from_slice(&self.now);
            return;
        }
        if self.n == 0 {
            self.t0 = t;
            self.lo.copy_from_slice(&self.now);
            self.hi.copy_from_slice(&self.now);
            self.tlo.fill(t);
            self.thi.fill(t);
        } else {
            for k in 0..self.now.len() {
                let v = self.now[k];
                if v < self.lo[k] || self.lo[k].is_nan() {
                    self.lo[k] = v;
                    self.tlo[k] = t;
                }
                if v > self.hi[k] || self.hi[k].is_nan() {
                    self.hi[k] = v;
                    self.thi[k] = t;
                }
            }
        }
        self.n += 1;
        if t - self.t0 >= self.bin {
            self.flush_to(t);
        }
    }
    /// The open bin as rows, up to its last folded step.
    fn flush(&mut self) {
        let t1 = self.tlo.iter().chain(self.thi.iter()).copied().fold(self.t0, f64::max);
        self.flush_to(t1);
    }
    fn flush_to(&mut self, t1: f64) {
        for second in [false, true] {
            if second && t1 <= self.t0 {
                break;
            }
            self.rows.push(if second { t1 } else { self.t0 });
            for k in 0..self.now.len() {
                let lo_first = self.tlo[k] <= self.thi[k];
                self.rows.push(if second == lo_first { self.hi[k] } else { self.lo[k] });
            }
        }
        self.n = 0;
    }
}

/// `sim.start: "rest"`: the live view starts with every node at 0 V and every capacitor empty (power-on), not from
/// the DC operating point, so a first RC visibly charges. New documents in the editor set it.
pub fn starts_at_rest(c: &Circuit) -> bool {
    c.file.sim.extra.get("start").and_then(|v| v.as_str()) == Some("rest")
}

/// The note the live engines give at load when the circuit's Setup asks for a gmin other than the live view's (D30): the
/// live view steps with the Setup's integration method (`method`: trapezoidal, Gear or backward Euler, as Simulate does)
/// and the default gmin, so a Setup gmin is the one solver setting it does not take. None when the Setup's gmin is the
/// default. The note names the Setup's method too when that is not the trapezoidal rule: the live view uses that method,
/// so the gmin is then the only difference the note is about.
fn setup_note_of(c: &Circuit) -> Option<Diag> {
    use crate::analysis::{Method, SimOptions};
    let (o, d) = (SimOptions::for_circuit(c), SimOptions::default());
    if o.gmin == d.gmin {
        return None;
    }
    let name = |m: Method| match m {
        Method::Trap => "the trapezoidal rule",
        Method::Gear => "the Gear method",
        Method::Euler => "the backward Euler method",
    };
    let (asks, uses) = if o.method != d.method {
        (format!("{} and a gmin of {}", name(o.method), crate::diag::eng(o.gmin, "S")), format!("{} and gmin {}", name(o.method), crate::diag::eng(d.gmin, "S")))
    } else {
        (format!("a gmin of {}", crate::diag::eng(o.gmin, "S")), format!("gmin {}", crate::diag::eng(d.gmin, "S")))
    };
    Some(Diag::warning(
        "W_LIVE_SETUP",
        format!("Setup asks for {asks}, which Simulate uses. The live view uses {uses}, so its waveforms can differ."),
        "Run Simulate for results with the Setup's gmin.",
    ))
}

/// Simulate's stop time as the document's Setup names it (`sim.simulate.stop`), for the live view's first step (see
/// `first_step`); None when the document names none.
fn sim_stop(c: &Circuit) -> Option<f64> {
    c.file.sim.simulate.as_ref().and_then(|s| s.stop).filter(|s| s.is_finite() && *s > 0.0)
}

/// Prepare the live run's first step from its max step `dt` as Simulate prepares its own (`analysis::tran`:
/// `start_tran_until(max step, stop)`), with the stop time of the document's Setup when it names one. Simulate's first
/// step is min(stop / 100, max step) / 100; the live view, which has no stop, took max step / 100, so a circuit whose
/// max step is above a hundredth of its stop time (the diode examples: 0.2 ms of 5 ms) started with a step 4 times
/// Simulate's and every later point differed in the last digits (live accuracy figure, 3.1). Only the first step comes
/// from the stop time. The first step is never larger than before (min(stop / 100, dt) <= dt).
/// The Setup's stop is also the live run's stop breakpoint (`stop_bp`, as Simulate sets it): Simulate shortens its last
/// steps to land on its stop (the gap split in two, and after a switch event a tenth of the way to it), so a live run
/// without that breakpoint took other steps over the last stretch before the stop (LV-ID2 mains-emi-filter: the last 16
/// of 8,710 steps). The live run lands on the stop as Simulate does and then runs on past it (the breakpoint lies behind it).
fn first_step(eng: &mut Engine, c: &Circuit, dt: f64) {
    let stop = sim_stop(c).unwrap_or(f64::INFINITY);
    eng.stop_bp = stop;
    eng.start_tran_until(dt, stop);
}

fn live_dt(c: &Circuit) -> f64 {
    match (c.file.sim.dt, c.file.sim.speed) {
        (Some(dt), _) if dt > 0.0 => dt.max(MIN_DT),
        (None, Some(sp)) if sp > 0.0 => (sp / 600.0).clamp(1e-12, 1e-2),
        _ => DEFAULT_DT,
    }
}

impl Live {
    /// The load note of the live engines when the Setup's gmin is not the live view's (D30), see setup_note_of.
    pub fn setup_note(c: &Circuit) -> Option<Diag> {
        setup_note_of(c)
    }

    /// Build the simulator and solve the DC operating point. The transient takes the integration method the circuit's
    /// Setup names (`sim.simulate.method`: trapezoidal, Gear or backward Euler), as Simulate does; the Setup's gmin stays
    /// Simulate's alone (see `setup_note`).
    pub fn new(c: &Circuit) -> Result<Live, Vec<Diag>> {
        let mut o = crate::analysis::SimOptions::for_circuit(c);
        o.gmin = crate::analysis::SimOptions::default().gmin;
        Live::new_with(c, &o)
    }

    /// `new` with solver settings (the defaults for the live view; tests and the convergence doctor use others).
    pub fn new_with(c: &Circuit, o: &crate::analysis::SimOptions) -> Result<Live, Vec<Diag>> {
        // like every analysis and `edit`: a circuit that was only parsed (not `load`ed) must give
        // diagnostics, not an out-of-range pin index in a device constructor
        let d = crate::checks::check(c);
        if crate::diag::has_errors(&d) {
            return Err(d);
        }
        let mut eng = Engine::new(c)?;
        o.apply(&mut eng);
        let mut notes = Vec::new();
        let secs = crate::doctor::stopwatch();
        let w0 = crate::doctor::dc_work();
        if crate::analysis::needs_uic(c) || starts_at_rest(c) {
            eng.uic_start();
        } else if let Err(first) = eng.op() {
            // the convergence doctor for the starting point: the same rungs and the same budget as an operating-point
            // analysis (analysis::op_with); the live view ran every rung in full (13 s native for a regulator whose load
            // resistor lost its ground, review_fuzz)
            let errs = vec![first];
            if !o.rescue || !crate::doctor::is_convergence_failure(&errs) {
                return Err(errs);
            }
            let budget = crate::doctor::Budget::with_work(secs(), crate::doctor::dc_work() - w0);
            let mut found = None;
            let mut tried: Vec<String> = Vec::new();
            for r in crate::doctor::rungs(o, 0.0, false) {
                if budget.spent() {
                    break;
                }
                let Ok(mut e2) = Engine::new(c) else { break };
                r.opts.apply(&mut e2);
                match e2.op_in(c) {
                    Ok(_) => {
                        found = Some((e2, r));
                        break;
                    }
                    Err(d) => {
                        if crate::doctor::is_convergence_failure(std::slice::from_ref(&d)) {
                            tried.push(r.words.to_string());
                        }
                    }
                }
            }
            drop(budget);
            match found {
                Some((e2, r)) => {
                    notes.push(crate::doctor::success(c, &errs, &r, 0.0));
                    eng = e2;
                }
                None => {
                    let mut out = errs;
                    if !tried.is_empty() {
                        out.push(crate::doctor::failure(c, &out, &tried));
                    }
                    return Err(out);
                }
            }
        }
        first_step(&mut eng, c, live_dt(c));
        eng.ring_note_once = true;
        let mut l = Live { circuit: c.clone(), eng, frame: Frame::default(), sampler: None, logic: None, stopped: None, clock: None, steps_per_ms: STEPS_PER_MS, explicit_budget: false, ro_buf: Vec::new(), fresh_edit: false, rescue: o.rescue, notes, dbg: Vec::new(), ramps: Vec::new(), ramp_seen: Vec::new() };
        l.init_readouts();
        // initial value of every digital channel at t = 0
        l.eng.record_digital();
        l.frame.net_of_point = c.net_of_point.clone();
        l.frame.net_names = c.nets.iter().map(|n| n.name.clone()).collect();
        l.refresh();
        if let Some(d) = l.eng.nonfinite_diag(&l.frame.pin_i) {
            return Err(vec![d]);
        }
        Ok(l)
    }

    /// Provide a millisecond clock (e.g. `performance.now()` in wasm).
    pub fn set_clock(&mut self, clock: Box<dyn FnMut() -> f64>) {
        self.clock = Some(clock);
    }

    /// Step budget per wall millisecond when no clock exists.
    /// Once set, `advance` also stops after `max_wall_ms * n` steps, clock or not.
    pub fn set_steps_per_ms(&mut self, n: f64) {
        self.steps_per_ms = n.max(1e-3);
        self.explicit_budget = true;
    }

    /// Change the live max step. 0, negative or NaN keep the present one; values below
    /// `MIN_DT` are raised to it (a 1e-300 s step never reaches the next frame).
    pub fn set_dt(&mut self, dt: f64) {
        if !(dt > 0.0) {
            return;
        }
        // Before the first step the first step is taken from this max step, as Simulate takes it from its own (D44: the
        // document's sim.dt went through serde_json's float parser, which is not correctly rounded, so 9.999999999999999e-6
        // came in as 1e-5 and the first step was 1.0000000000000002e-7 where Simulate's was 1e-7; every later step then
        // differed). After that only the limit changes.
        if self.eng.steps == 0 {
            first_step(&mut self.eng, &self.circuit, dt.max(MIN_DT));
        } else {
            self.eng.set_max_step(dt.max(MIN_DT));
        }
    }

    fn now_ms(&mut self) -> Option<f64> {
        if let Some(c) = self.clock.as_mut() {
            return Some(c());
        }
        native_ms()
    }

    /// Step until `sim_seconds` of simulated time passed or `max_wall_ms` elapsed.
    pub fn advance(&mut self, sim_seconds: f64, max_wall_ms: f64) -> Report {
        let mut rep = Report { t: self.eng.t, ..Report::default() };
        rep.diags.append(&mut self.notes);
        if let Some(d) = &self.stopped {
            rep.stopped = true;
            rep.diags.push(d.clone());
            return rep;
        }
        // a program halted by its debugger holds the circuit where it is until `debug` resumes it
        if !self.dbg.is_empty() && self.debug_halted().is_some() {
            return rep;
        }
        // NaN or negative wall budget: one batch of steps (never an endless loop on `now - s >= NaN`)
        let max_wall_ms = if max_wall_ms >= 0.0 { max_wall_ms } else { 0.0 };
        let t0 = self.eng.t;
        let target = t0 + sim_seconds.max(0.0);
        let start = self.now_ms();
        let budget = if start.is_none() || self.explicit_budget { (max_wall_ms * self.steps_per_ms).max(1.0) as u64 } else { u64::MAX };
        let rej0 = self.eng.rejected;
        let mut n: u64 = 0;
        while self.eng.t < target - 1e-15 * target.abs().max(1e-30) {
            if !self.ramps.is_empty() {
                self.apply_ramps(&mut rep.diags);
            }
            let stepped = self.eng.step();
            // The first step after a topology edit starts from the node voltages carried over by grid point, and for parts that
            // moved into a module (new ids, new places) a guess that mixes carried and fresh values: a nonlinear part can then
            // fail to converge or give a singular matrix where the circuit is fine (a transistor stage grouped into a module).
            // That step is retried once from the document's own start (rest or operating point), as a load would, keeping the time.
            if stepped.is_err() && self.fresh_edit {
                self.fresh_edit = false;
                if self.restart_in_place().is_ok() {
                    continue;
                }
            }
            // the convergence doctor: a step that did not converge is tried again with other settings, kept once one works
            let stepped = match stepped {
                Err(d) if self.rescue && crate::doctor::is_convergence_failure(std::slice::from_ref(&d)) => match self.rescue_step(&d) {
                    Some(note) => {
                        rep.diags.push(note);
                        Ok(())
                    }
                    None => Err(d),
                },
                other => other,
            };
            if let Err(d) = stepped {
                self.stopped = Some(d.clone());
                rep.diags.push(d);
                rep.stopped = true;
                break;
            }
            self.fresh_edit = false;
            if let Some(s) = self.sampler.as_mut() {
                s.on_step(&self.eng);
            }
            if let Some(w) = self.logic.as_mut() {
                w.on_step(&self.eng);
            }
            n += 1;
            if !self.dbg.is_empty() && self.debug_halted().is_some() {
                break;
            }
            if n >= budget {
                rep.budget_hit = true;
                break;
            }
            if n.is_multiple_of(16) {
                if let (Some(s), Some(now)) = (start, self.now_ms()) {
                    if now - s >= max_wall_ms {
                        rep.budget_hit = true;
                        break;
                    }
                }
            }
        }
        if !self.eng.diags.is_empty() {
            let ds: Vec<Diag> = std::mem::take(&mut self.eng.diags);
            for d in ds {
                if d.is_error() && self.stopped.is_none() {
                    self.stopped = Some(d.clone());
                    rep.stopped = true;
                }
                rep.diags.push(d);
            }
        }
        self.refresh();
        if self.stopped.is_none() {
            if let Some(d) = self.eng.nonfinite_diag(&self.frame.pin_i) {
                self.stopped = Some(d.clone());
                rep.stopped = true;
                rep.diags.push(d);
            }
        }
        rep.steps = n as u32;
        rep.rejected = (self.eng.rejected - rej0) as u32;
        rep.t = self.eng.t;
        rep.advanced = self.eng.t - t0;
        if let (Some(s), Some(now)) = (start, self.now_ms()) {
            rep.wall_ms = now - s;
        }
        rep
    }

    /// The convergence doctor for the live view: the failed step is tried again with a patient DC solve, a raised gmin,
    /// Gear and a smaller maximum step, one after another and keeping what was changed once a step goes through. Returns
    /// the note for the Diagnostics panel when one worked (the engine is left with those settings), else restores the
    /// settings and returns None.
    fn rescue_step(&mut self, first: &Diag) -> Option<Diag> {
        use serde_json::json;
        let saved = (self.eng.opts.clone(), self.eng.force_be, self.eng.max_step);
        let was_gear = self.eng.gear2;
        let ms = self.eng.max_step;
        let mut rungs: Vec<(String, serde_json::Value)> = vec![("a slower, finer DC solve and more Newton iterations".into(), serde_json::Value::Null)];
        for g in [1e-9, 1e-7] {
            if self.eng.opts.gmin < g {
                rungs.push((format!("a gmin of {} (the conductance that holds a net with no DC path to ground)", crate::diag::eng(g, "S")), json!({ "gmin": g })));
            }
        }
        if !self.eng.force_be && !self.eng.gear2 {
            rungs.push(("Gear integration (second order, damps ringing)".into(), json!({ "method": "gear" })));
        }
        if ms.is_finite() {
            rungs.push((format!("a maximum step of {}", crate::diag::eng(ms / 10.0, "s")), json!({ "maxStep": ms / 10.0 })));
        }
        // each rung adds to the ones before it: they are cumulative here (the run is already under way)
        for (words, apply) in rungs {
            if apply.is_null() {
                self.eng.opts.patient = true;
                self.eng.opts.itl_dc = self.eng.opts.itl_dc.max(400);
                self.eng.opts.itl_tran = self.eng.opts.itl_tran.max(100);
            } else if let Some(g) = apply.get("gmin").and_then(|v| v.as_f64()) {
                self.eng.opts.gmin = self.eng.opts.gmin.max(g);
            } else if apply.get("method").is_some() {
                self.eng.gear2 = true;
            } else if let Some(m) = apply.get("maxStep").and_then(|v| v.as_f64()) {
                self.eng.set_max_step(m);
            }
            if self.eng.step().is_ok() {
                // what the user can write into the setup to start this way: everything changed so far
                let mut all = serde_json::Map::new();
                if self.eng.opts.gmin > saved.0.gmin {
                    all.insert("gmin".into(), json!(self.eng.opts.gmin));
                }
                if self.eng.gear2 && !was_gear {
                    all.insert("method".into(), json!("gear"));
                }
                if self.eng.max_step < saved.2 {
                    all.insert("maxStep".into(), json!(self.eng.max_step));
                }
                let apply = if all.is_empty() { serde_json::Value::Null } else { all.into() };
                return Some(crate::doctor::note(&self.circuit, std::slice::from_ref(first), &words, &apply));
            }
        }
        self.eng.opts = saved.0;
        self.eng.gear2 = was_gear;
        self.eng.force_be = saved.1;
        self.eng.set_max_step(if saved.2.is_finite() { saved.2 } else { 0.0 });
        None
    }

    /// Rebuild the engine for the circuit as it is, from the document's start state (rest, or the operating point), at the
    /// time reached. Nothing is kept but the clock; used when a topology edit's carried-over guess does not solve.
    fn restart_in_place(&mut self) -> Result<(), ()> {
        let c = self.circuit.clone();
        let mut ne = Engine::new(&c).map_err(|_| ())?;
        if crate::analysis::needs_uic(&c) || starts_at_rest(&c) {
            ne.uic_start();
        } else {
            ne.opts.from_rest = self.eng.opts.from_rest;
            ne.opts.past_singular = self.eng.opts.past_singular;
            ne.op_in(&c).map_err(|_| ())?;
        }
        ne.start_tran(self.kept_max_step(&c));
        ne.ring_note_once = true;
        ne.t = self.eng.t;
        // the time history starts at the time reached, as after `init_from` (`start_tran` ran at t = 0 and left zeros: the
        // truncation estimate of the second and third step then divided by the time instead of the step)
        ne.times = [ne.t; 4];
        // the Setup's stop stays a breakpoint (first_step); one behind the time reached is never taken
        ne.stop_bp = sim_stop(&c).unwrap_or(f64::INFINITY);
        ne.opts = self.eng.opts.clone();
        // the integration method is engine state apart from the tolerances (gear2 / force_be): keep the run's method
        ne.gear2 = self.eng.gear2;
        ne.force_be = self.eng.force_be;
        self.eng = ne;
        self.stopped = None;
        self.dbg.clear();
        self.init_readouts();
        self.eng.record_digital();
        Ok(())
    }

    fn init_readouts(&mut self) {
        self.frame.extra_names = self.eng.readout_names();
        self.frame.extra = self.frame.extra_names.iter().map(|n| vec![f64::NAN; n.len()]).collect();
    }

    fn refresh(&mut self) {
        let e = &self.eng;
        let f = &mut self.frame;
        f.t = e.t;
        f.dt = e.h_last;
        f.iters = e.iters;
        f.node_v.clear();
        f.node_v.extend_from_slice(&e.x[..e.nnodes]);
        e.pin_currents_into(&mut f.pin_i);
        e.powers_into(&f.pin_i, &mut f.power);
        e.states_into(&mut f.state);
        e.readouts_into(&mut f.extra, &mut self.ro_buf);
        f.internal_i.resize(f.pin_i.len(), 0.0);
        for (k, pi) in f.pin_i.iter().enumerate() {
            let s: f64 = pi.iter().sum();
            // round-off of balanced parts is not an internal supply
            let scale = pi.iter().fold(0.0f64, |m, &x| m.max(x.abs()));
            f.internal_i[k] = if s.abs() <= 1e-9 * scale + 1e-10 { 0.0 } else { -s };
        }
    }

    pub fn frame(&self) -> &Frame {
        &self.frame
    }

    /// Take a scope row on every step from now on (see StepSampler); empty lists stop it. `bin`: seconds of run per
    /// pair of rows.
    pub fn set_sampler(&mut self, nets: &[i32], parts: &[u32], bin: f64) {
        if nets.is_empty() && parts.is_empty() {
            self.sampler = None;
            return;
        }
        let nc = nets.len() + parts.len();
        self.sampler = Some(StepSampler {
            nets: nets.to_vec(),
            parts: parts.to_vec(),
            bin,
            now: vec![0.0; nc],
            lo: vec![0.0; nc],
            hi: vec![0.0; nc],
            tlo: vec![0.0; nc],
            thi: vec![0.0; nc],
            ..StepSampler::default()
        });
    }

    /// Watch these nets for the logic analyzer from now on, each against its threshold (volts), on every step (see
    /// LogicWatch); an empty list stops it. The current level of each is logged at once.
    pub fn set_logic(&mut self, nets: &[i32], thr: &[f64]) {
        self.logic = if nets.is_empty() { None } else { Some(LogicWatch::new(nets, thr, &self.eng)) };
    }

    /// The logic edges since the last call as `[t, channel, level]` triples (drains the log).
    pub fn take_logic(&mut self) -> Vec<f64> {
        self.logic.as_mut().map_or_else(Vec::new, |w| std::mem::take(&mut w.log))
    }

    pub fn set_sampler_bin(&mut self, bin: f64) {
        if let Some(s) = self.sampler.as_mut() {
            s.bin = bin;
        }
    }

    /// Floats of scope rows waiting in the sampler.
    pub fn sampled_len(&self) -> usize {
        self.sampler.as_ref().map_or(0, |s| s.rows.len())
    }

    /// Move the waiting rows into `out` (as many whole floats as fit, oldest first).
    pub fn take_samples(&mut self, out: &mut [f64]) -> usize {
        let Some(s) = self.sampler.as_mut() else { return 0 };
        let n = s.rows.len().min(out.len());
        out[..n].copy_from_slice(&s.rows[..n]);
        s.rows.drain(..n);
        n
    }

    pub fn circuit(&self) -> &Circuit {
        &self.circuit
    }

    /// Digital trace names (part.signal, width) for the logic analyzer.
    pub fn digital_names(&self) -> Vec<(String, u8)> {
        self.eng.digital_names.iter().map(|(_, n, w)| (n.clone(), *w)).collect()
    }

    /// Digital channels: (full name "U3.q0", width, part id). Index = channel id.
    pub fn digital_channels(&self) -> Vec<(String, u8, String)> {
        self.eng.digital_names.iter().map(|(i, n, w)| (n.clone(), *w, self.eng.parts[*i].id.clone())).collect()
    }

    /// Digital changes recorded so far: (t, signal index, value). Drains the log.
    pub fn take_digital(&mut self) -> Vec<(f64, usize, u64)> {
        std::mem::take(&mut self.eng.digital_log)
    }

    /// Console lines from parts (ctrl `log()` / `print`): (time, part id, text). Drains the log.
    pub fn take_logs(&mut self) -> Vec<(f64, String, String)> {
        std::mem::take(&mut self.eng.logs)
    }

    /// Newton iterations of the run since it was built, rejected steps included.
    pub fn newton_iterations(&self) -> u64 {
        self.eng.total_iters
    }

    /// True if an error stopped the simulation.
    pub fn is_stopped(&self) -> bool {
        self.stopped.is_some()
    }

    /// Restart from the DC operating point at t = 0.
    pub fn reset(&mut self) -> Result<(), Vec<Diag>> {
        let c = self.circuit.clone();
        let n = Live::new(&c)?;
        let clock = self.clock.take();
        let (spm, eb) = (self.steps_per_ms, self.explicit_budget);
        *self = Live { clock, steps_per_ms: spm, explicit_budget: eb, ..n };
        Ok(())
    }

    /// The program debugger of a part (an `mcu` running the MCU language): `cmd` is `{"op": "bp", "lines": [..]}`,
    /// `{"op": "pause"}`, `{"op": "step"}`, `{"op": "cont"}`, `{"op": "state"}` or `{"op": "off"}`. Returns the state
    /// (halted, line, variables, pins, buses). A resumed program runs the rest of the present instant at once; its pin
    /// changes restart the integration as a change in a step does. The live view stops after a step in which an armed
    /// part halted (`debug_halted`).
    pub fn debug(&mut self, part: &str, cmd: &serde_json::Value) -> Result<serde_json::Value, Diag> {
        let Some(pi) = self.circuit.part_index(part) else {
            return Err(Diag::error(codes::E_PARAM, format!("There is no part {part}."), "Pick an existing part id."));
        };
        let eng = &mut self.eng;
        let Some((state, changed)) = eng.devs[pi].debug(cmd, &eng.x) else {
            return Err(Diag::error(codes::E_PARAM, format!("{part} has no program to debug."), "Debug an MCU part that runs the MCU language.").with_parts([part.to_string()]));
        };
        let armed = state.get("armed").and_then(|v| v.as_bool()).unwrap_or(false);
        self.dbg.retain(|&i| i != pi);
        if armed {
            self.dbg.push(pi);
        }
        self.eng.after_device_change(changed);
        if changed {
            self.refresh();
        }
        Ok(state)
    }

    /// The first armed part whose program is halted (at a breakpoint or after a step).
    pub fn debug_halted(&self) -> Option<&str> {
        self.dbg.iter().find(|&&i| self.eng.devs[i].debug_halted()).map(|&i| self.circuit.parts[i].id.as_str())
    }

    /// Text typed into the Console for a part that takes it (a USB-UART bridge sends it on TXD).
    pub fn send_text(&mut self, part: &str, text: &str) -> Result<(), Diag> {
        let Some(pi) = self.circuit.part_index(part) else {
            return Err(Diag::error(codes::E_PARAM, format!("There is no part {part}."), "Pick an existing part id."));
        };
        if self.eng.devs[pi].text_in(text) {
            Ok(())
        } else {
            Err(Diag::error(codes::E_PARAM, format!("{part} does not take text from the Console."), "Send text to a USB-UART bridge (chip, variant usb_uart).").with_parts([part.to_string()]))
        }
    }

    /// Change one parameter while running.
    pub fn set_param(&mut self, part: &str, key: &str, value: f64) -> Result<(), Diag> {
        // a bypassed part is not in the netlist: its value is kept in the file and counts once it is back in the circuit
        if self.circuit.bypassed(part).is_some() {
            return Ok(());
        }
        let Some(pi) = self.circuit.part_index(part) else {
            return Err(Diag::error(codes::E_PARAM, format!("There is no part {part}."), "Pick an existing part id."));
        };
        // a value set outright ends a ramp of the same parameter (and the spacing of a drag starts again)
        if !self.ramps.is_empty() || !self.ramp_seen.is_empty() {
            self.ramps.retain(|r| !(r.pi == pi && r.key == key));
            self.ramp_seen.retain(|r| !(r.0 == pi && r.1 == key));
        }
        let same = self.circuit.parts[pi].p.get(key).and_then(|v| v.as_f64()) == Some(value);
        // a value set outright is a new circuit from here: the integration starts again with a short step (D46); a ramp's
        // small moves (apply_ramps) keep the step
        self.apply_param(pi, part, key, value).map(|inplace| {
            if inplace && !same {
                self.eng.restart_step();
            }
        })
    }

    /// A parameter turned like a real potentiometer while running (a slider being dragged): instead of jumping to
    /// `value` at the present engine time, it moves there linearly over the simulated time that passed between the
    /// previous value of this drag and this one (`first_span` when there was none within `max_span`), never longer
    /// than `max_span`. The ramp ends exactly on `value`, so the part is then as if `value` had been set directly, and it
    /// never runs ahead of the values given: it only goes towards the newest one. A newer value before the ramp ended
    /// starts a new ramp from where the parameter is. A parameter with no number to start from, a stopped engine or a
    /// span of 0 is set directly (`set_param`); a part that cannot change in place (it rebuilds) ends on the value at once.
    pub fn ramp_param(&mut self, part: &str, key: &str, value: f64, first_span: f64, max_span: f64) -> Result<(), Diag> {
        // a bypassed part is not in the netlist: its value is kept in the file and counts once it is back in the circuit
        if self.circuit.bypassed(part).is_some() {
            return Ok(());
        }
        let Some(pi) = self.circuit.part_index(part) else {
            return Err(Diag::error(codes::E_PARAM, format!("There is no part {part}."), "Pick an existing part id."));
        };
        let now = self.eng.t;
        let cur = match self.ramps.iter().find(|r| r.pi == pi && r.key == key) {
            Some(r) => Some(r.last),
            None => self.circuit.parts[pi].p.get(key).and_then(|v| v.as_f64()),
        };
        let seen = self.ramp_seen.iter().find(|r| r.0 == pi && r.1 == key).map(|r| r.2);
        let left = self.ramps.iter().find(|r| r.pi == pi && r.key == key).map(|r| r.t1 - now).unwrap_or(0.0);
        let gap = seen.map(|t| now - t).filter(|g| *g > 0.0 && *g <= max_span);
        // the ramp goes a little past the time the next value is expected (RAMP_LEAD times the last gap), so a value that
        // arrives late finds the parameter still moving and the trace shows no flat row between ramps; the next value
        // starts from where the parameter is, and the last one ends exactly on its value
        let span = (gap.unwrap_or(first_span) * RAMP_LEAD).max(left).min(max_span);
        let Some(cur) = cur.filter(|c| c.is_finite() && value.is_finite() && span > 0.0 && span.is_finite() && self.stopped.is_none()) else {
            return self.set_param(part, key, value);
        };
        // the end value is checked as `set_param` checks it before anything moves (a bad value is refused, no ramp)
        let mut np = self.circuit.parts[pi].clone();
        np.p.insert(key.to_string(), serde_json::json!(value));
        let mut ds = Vec::new();
        crate::params::check_part(&np, &mut ds);
        if let Some(d) = ds.into_iter().find(|d| d.is_error()) {
            return Err(d);
        }
        self.ramps.retain(|r| !(r.pi == pi && r.key == key));
        self.ramps.push(Ramp { pi, key: key.to_string(), from: cur, to: value, t0: now, t1: now + span, last: cur, next: now });
        match self.ramp_seen.iter_mut().find(|r| r.0 == pi && r.1 == key) {
            Some(r) => r.2 = now,
            None => self.ramp_seen.push((pi, key.to_string(), now)),
        }
        Ok(())
    }

    /// Ramps in progress.
    pub fn ramping(&self) -> usize {
        self.ramps.len()
    }

    /// Before a step: each ramp's value at the time the step aims at (the engine's next step from now; exactly the end
    /// value from the ramp's end on). A part that turned out not to change in place, or a value refused on the way,
    /// ends its ramp on the end value at once.
    fn apply_ramps(&mut self, diags: &mut Vec<Diag>) {
        let h = self.eng.h.min(self.eng.max_step);
        let t = if h > 0.0 && h.is_finite() { self.eng.t + h } else { self.eng.t };
        let list = std::mem::take(&mut self.ramps);
        let mut keep = Vec::with_capacity(list.len());
        for mut r in list {
            let v = r.at(t);
            let done = v == r.to;
            // A value given at every step is chased by whatever depends on it: a duty ramp moves the next edge of a pulse a little
            // ahead after each step that lands on it, so the engine took steps of picoseconds and never passed the edge. Values
            // are given at most 1024 times over a ramp (a ramp of a few steps still gets every step), and the last one exactly.
            if !done && self.eng.t < r.next {
                keep.push(r);
                continue;
            }
            if v != r.last || done {
                let id = self.circuit.parts[r.pi].id.clone();
                match self.apply_param(r.pi, &id, &r.key, v) {
                    Ok(true) => {
                        r.last = v;
                        r.next = self.eng.t + (r.t1 - r.t0) / 1024.0;
                    }
                    Ok(false) | Err(_) if !done => {
                        if let Err(d) = self.apply_param(r.pi, &id, &r.key, r.to) {
                            diags.push(d);
                        }
                        continue;
                    }
                    Ok(false) => {}
                    Err(d) => diags.push(d),
                }
            }
            if !done {
                keep.push(r);
            }
        }
        keep.append(&mut self.ramps);
        self.ramps = keep;
    }

    /// `set_param` on a part index. Ok(true): changed in place; Ok(false): the circuit was rebuilt (`edit`).
    fn apply_param(&mut self, pi: usize, part: &str, key: &str, value: f64) -> Result<bool, Diag> {
        if !value.is_finite() {
            // serde_json stores NaN / inf as null, which the part would read as "not given" (its default)
            return Err(Diag::error(
                codes::E_PARAM,
                format!("{part} parameter {key} = {value} is not a finite number."),
                format!("Set {part} {key} to a finite number."),
            )
            .with_parts([part.to_string()]));
        }
        // a slider sends this many times a second: touch the one part, not a copy of the circuit
        let mut np = self.circuit.parts[pi].clone();
        np.p.insert(key.to_string(), serde_json::json!(value));
        let mut ds = Vec::new();
        crate::params::check_part(&np, &mut ds);
        if let Some(d) = ds.into_iter().find(|d| d.is_error()) {
            return Err(d);
        }
        // an isolated ground's barrier belongs to its domain and sits on the domain's first symbol: an edit on any
        // symbol of the domain goes through the file and the barrier rule again (fast edit path: the barrier updates)
        if np.kind == "gnd" && matches!(key, "r_iso" | "c_iso") {
            let mut c = self.circuit.clone();
            if let Some(fp) = c.file.parts.get_mut(pi) {
                fp.p.insert(key.to_string(), serde_json::json!(value));
            }
            crate::circuit::remark_iso_barriers(&mut c);
            return self.edit_keeping_ramps(&c).map(|_| false).map_err(|mut v| v.remove(0));
        }
        let pre = self.eng.charges_of(pi);
        let rebuild = crate::devices::needs_rebuild(&self.circuit.parts[pi], &np);
        match if rebuild { Ok(false) } else { self.eng.devs[pi].update(&np) } {
            Ok(true) => {
                self.eng.keep_on_update(pi, &self.circuit.parts[pi], &np, pre);
                self.eng.refresh_part_ref(pi, &np);
                // a frequency or period set while running is the device's own step limit from now on, as `edit` takes it
                // (hunt HL1: a sine raised from 50 Hz to 10 kHz by the Inspector kept the 33 us step, 3 steps a cycle)
                self.eng.refresh_dev_max_step();
                self.circuit.parts[pi] = np;
                if let Some(fp) = self.circuit.file.parts.get_mut(pi) {
                    fp.p.insert(key.to_string(), serde_json::json!(value));
                }
                self.eng.reset_order();
                Ok(true)
            }
            Ok(false) => {
                let mut c = self.circuit.clone();
                c.parts[pi] = np;
                if let Some(fp) = c.file.parts.get_mut(pi) {
                    fp.p.insert(key.to_string(), serde_json::json!(value));
                }
                self.edit_keeping_ramps(&c).map(|_| false).map_err(|mut v| v.remove(0))
            }
            Err(d) => Err(d),
        }
    }

    /// `edit` for a parameter change (the same parts in the same order): the other parameters' ramps go on.
    fn edit_keeping_ramps(&mut self, c: &Circuit) -> Result<(), Vec<Diag>> {
        let (r, s) = (std::mem::take(&mut self.ramps), std::mem::take(&mut self.ramp_seen));
        let out = self.edit(c);
        self.ramps = r;
        self.ramp_seen = s;
        out
    }

    /// The live max step for an engine rebuilt for `c`: the present one (setDt's, or the circuit's own) unless `c` brings a
    /// new circuit step of its own (sim.dt, or the speed without one), as `edit`'s fast path keeps it (HL2).
    fn kept_max_step(&self, c: &Circuit) -> f64 {
        let ms = self.eng.max_step;
        if live_dt(c) != live_dt(&self.circuit) || !(ms.is_finite() && ms > 0.0) {
            live_dt(c)
        } else {
            ms
        }
    }

    /// Same part ids, types and pin nets in the same order, same net count.
    fn same_topology(&self, c: &Circuit) -> bool {
        let o = &self.circuit;
        o.nets.len() == c.nets.len()
            && o.parts.len() == c.parts.len()
            && o.parts.iter().zip(&c.parts).all(|(a, b)| a.id == b.id && a.kind == b.kind && a.nets == b.nets)
    }

    /// Topology edit: keeps node voltages where grid points survive,
    /// inductor currents and discrete states by part id.
    pub fn edit(&mut self, c: &Circuit) -> Result<(), Vec<Diag>> {
        let d = crate::checks::check(c);
        if crate::diag::has_errors(&d) {
            return Err(d);
        }
        // the document's own values come with the edit: a ramp towards one of them has nothing left to do
        self.ramps.clear();
        self.ramp_seen.clear();
        // fast path: same parts on the same nets (moves, parameter edits): update devices in place
        if self.same_topology(c) {
            let mut ok = true;
            let mut changed = false;
            for (i, p) in c.parts.iter().enumerate() {
                let o = &self.circuit.parts[i];
                if o.p != p.p || o.variant != p.variant {
                    changed = true;
                    let pre = self.eng.charges_of(i);
                    match if crate::devices::needs_rebuild(o, p) { Ok(false) } else { self.eng.devs[i].update(p) } {
                        Ok(true) => self.eng.keep_on_update(i, o, p, pre),
                        Ok(false) => {
                            ok = false;
                            break;
                        }
                        Err(e) => return Err(vec![e]),
                    }
                }
            }
            if ok {
                self.eng.reset_order();
                self.eng.refresh_part_refs(c);
                // a changed Setup integration method reaches the running engine, as the convergence doctor's switch does
                let m = crate::analysis::SimOptions::for_circuit(c).method;
                if m != crate::analysis::SimOptions::for_circuit(&self.circuit).method {
                    self.eng.gear2 = m == crate::analysis::Method::Gear;
                    self.eng.force_be = m == crate::analysis::Method::Euler;
                }
                // a changed frequency or period changes the device's own step limit
                self.eng.refresh_dev_max_step();
                // a new sim.dt (or speed without one) is the live max step from now on, as on the slow path
                if live_dt(c) != live_dt(&self.circuit) {
                    self.eng.set_max_step(live_dt(c));
                }
                // a changed value: the integration starts again with a short step, as set_param does (D46)
                if changed {
                    self.eng.restart_step();
                }
                self.circuit = c.clone();
                self.circuit.diags = d;
                self.stopped = None;
                self.frame.net_of_point = c.net_of_point.clone();
                self.frame.net_names = c.nets.iter().map(|n| n.name.clone()).collect();
                self.refresh();
                return Ok(());
            }
        }
        let mut ne = Engine::new(c)?;
        let old = &self.eng;
        let mut x = vec![0.0; ne.x.len()];
        // node voltages through shared grid points
        for (k, &n) in &c.net_of_point {
            if n == 0 || x[n] != 0.0 {
                continue;
            }
            if let Some(&on) = self.circuit.net_of_point.get(k) {
                x[n] = old.x[on];
            }
        }
        let _ = point_key;
        // internal unknowns and branch currents by owner part id and order, nodes and branch currents counted apart (a part
        // that gets a new internal node, an ESR, must not have its branch current read as that node's voltage)
        let mut old_by: std::collections::HashMap<(String, bool, usize), f64> = std::collections::HashMap::new();
        let mut cnt: std::collections::HashMap<(String, bool), usize> = std::collections::HashMap::new();
        for (k, u) in old.unk.iter().enumerate() {
            if let Some(p) = u.part {
                let id = old.parts[p].id.clone();
                let c = cnt.entry((id.clone(), u.is_current)).or_insert(0);
                old_by.insert((id, u.is_current, *c), old.x[k]);
                *c += 1;
            }
        }
        cnt.clear();
        for k in 0..ne.unk.len() {
            if let Some(p) = ne.unk[k].part {
                let id = ne.parts[p].id.clone();
                let is_current = ne.unk[k].is_current;
                let c = cnt.entry((id.clone(), is_current)).or_insert(0);
                if let Some(v) = old_by.get(&(id, is_current, *c)) {
                    x[k] = *v;
                } else if !ne.unk[k].is_current && (ne.unk_name(k).ends_with("internal node esr") || ne.unk_name(k).ends_with("internal node esl")) {
                    // a capacitor that got an ESR or ESL: the new node between the pin and the plate starts at the pin's voltage
                    // (at 0 V the plate would see 0 V across it and the capacitor would be empty)
                    x[k] = x[ne.parts[p].nets[0]];
                }
                *c += 1;
            }
        }
        // discrete device state, by part id and type
        let old_idx: std::collections::HashMap<(&str, &str), usize> = old.parts.iter().enumerate().map(|(k, q)| ((q.id.as_str(), q.kind.as_str()), k)).collect();
        let pairs: Vec<(usize, usize)> = ne.parts.iter().enumerate().filter_map(|(i, p)| old_idx.get(&(p.id.as_str(), p.kind.as_str())).map(|&oi| (i, oi))).collect();
        for &(i, oi) in &pairs {
            let s = old.devs[oi].save();
            if !s.is_empty() {
                ne.devs[i].restore(&s);
            }
        }
        ne.t = old.t;
        ne.opts = old.opts.clone();
        // the rebuilt engine takes the integration method of the circuit it is built for (the Setup's, as Simulate does)
        let m = crate::analysis::SimOptions::for_circuit(c).method;
        ne.gear2 = m == crate::analysis::Method::Gear;
        ne.force_be = m == crate::analysis::Method::Euler;
        drop(old_idx);
        for &(i, oi) in &pairs {
            if let Some(st) = self.eng.devs[oi].take_state() {
                ne.devs[i].give_state(st);
            }
        }
        ne.init_from(&x);
        // the live max step set from outside (setDt: the page's timebase and Live quality) stays, as on the fast path; a new
        // sim.dt (or speed without one) replaces it (hunt HL2: a value that rebuilds the part, a capacitor's ESR typed in the
        // Inspector, went back to the document's step, 100 times the one the page had set, and the page did not know)
        ne.stop_bp = sim_stop(c).unwrap_or(f64::INFINITY);
        ne.start_tran(self.kept_max_step(c));
        ne.ring_note_once = true;
        self.eng = ne;
        // new devices: their debugger is off until the caller sets the breakpoints again
        self.dbg.clear();
        self.circuit = c.clone();
        self.circuit.diags = d;
        self.stopped = None;
        self.fresh_edit = true;
        self.frame.net_of_point = c.net_of_point.clone();
        self.frame.net_names = c.nets.iter().map(|n| n.name.clone()).collect();
        self.init_readouts();
        self.eng.record_digital();
        self.refresh();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::CrMath as _;

    fn circuit(rx: i32) -> Circuit {
        let json = format!(
            r#"{{"bsc":1,"parts":[
              {{"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{{"v":5}}}},
              {{"id":"R1","type":"res","pins":[[{rx},0],[{rx},4]],"p":{{"r":1000}}}},
              {{"id":"G","type":"gnd","pins":[[0,4]]}}],
              "wires":[],"labels":[{{"name":"A","at":[0,0]}},{{"name":"A","at":[{rx},0]}},{{"name":"0","at":[{rx},4]}}]}}"#
        );
        crate::load(&json).unwrap()
    }

    /// A sine's own step limit (20 steps a cycle) follows a live frequency edit on the fast path, both ways: before, a
    /// 50 Hz source raised to 1 MHz kept stepping at 1 ms (the new sine undersampled), and back down kept 50 ns.
    #[test]
    fn edit_refreshes_the_source_step_limit() {
        let doc = |f: f64| crate::load(&format!(r#"{{"bsc":1,"sim":{{"dt":1e-3}},"parts":[
              {{"id":"V1","type":"vsin","pins":[[0,0],[0,4]],"p":{{"amp":1,"freq":{f}}}}},
              {{"id":"R1","type":"res","pins":[[0,0],[0,4]],"p":{{"r":1000}}}},
              {{"id":"G","type":"gnd","pins":[[0,4]]}}],"wires":[],"labels":[]}}"#)).unwrap();
        let mut l = Live::new(&doc(50.0)).unwrap();
        assert!((l.eng.effective_max() - 1e-3).abs() < 1e-12, "{}", l.eng.effective_max());
        l.edit(&doc(1e6)).unwrap();
        assert!(l.eng.effective_max() <= 1.0 / 20e6 * 1.0001, "1 MHz: max step {}", l.eng.effective_max());
        l.edit(&doc(50.0)).unwrap();
        assert!((l.eng.effective_max() - 1e-3).abs() < 1e-12, "back to 50 Hz: max step {}", l.eng.effective_max());
    }

    /// A new sim.dt reaches the engine on the fast edit path (same parts and nets).
    #[test]
    fn edit_applies_new_dt() {
        let mut l = Live::new(&circuit(10)).unwrap();
        let mut c = circuit(10);
        c.file.sim.dt = Some(3e-7);
        l.edit(&c).unwrap();
        assert_eq!(l.eng.max_step, 3e-7);
    }

    /// `sim.start: "rest"`: the live view starts with the capacitor empty (power-on), not at the operating point.
    #[test]
    fn start_at_rest_charges_the_capacitor() {
        let json = r#"{"bsc":1,"sim":{"start":"rest"},"parts":[{"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":5}},
          {"id":"R1","type":"res","pins":[[0,0],[4,0]],"p":{"r":1000}},{"id":"C1","type":"cap","pins":[[4,0],[4,4]],"p":{"c":1e-6}},
          {"id":"G","type":"gnd","pins":[[0,4]]}],"wires":[[0,4,4,4]]}"#;
        let c = crate::load(json).unwrap();
        let out = c.net_at([4, 0]).unwrap();
        let mut l = Live::new(&c).unwrap();
        assert!(l.frame().node_v[out].abs() < 1e-9, "{}", l.frame().node_v[out]);
        l.advance(1e-3, 1e9);
        let v = l.frame().node_v[out];
        assert!((v - 5.0 * (1.0 - (-1.0f64).cr_exp())).abs() < 0.05, "one time constant: {v}");
        let op = crate::load(&json.replace(r#""start":"rest""#, r#""speed":0.001"#)).unwrap();
        assert!((Live::new(&op).unwrap().frame().node_v[out] - 5.0).abs() < 1e-6);
    }

    /// A moved part keeps its nets: the fast edit path must still tell diagnostics where it is now.
    #[test]
    fn edit_moves_part_refs() {
        let mut l = Live::new(&circuit(10)).unwrap();
        assert_eq!(l.eng.parts[1].pins, vec![[10, 0], [10, 4]]);
        l.edit(&circuit(20)).unwrap();
        assert_eq!(l.eng.parts[1].pins, vec![[20, 0], [20, 4]]);
        l.set_param("R1", "r", 2000.0).unwrap();
        assert_eq!(l.eng.parts[1].pins, vec![[20, 0], [20, 4]]);
    }

    /// `restart_in_place` builds the engine with `start_tran` at t = 0 and then sets `t`: the engine's time history
    /// (`times`) must start at the time reached, as after `init_from`, or the truncation estimate of the second and third
    /// step divides by the time instead of the step (FR1: 2 of 48 restarts of a diode / RC circuit, over four time
    /// constants, four maximum steps and three restart times, took other steps with the history at zero).
    #[test]
    fn restart_in_place_starts_the_time_history_at_the_time_reached() {
        let c = crate::load(r#"{"bsc":1,"parts":[
              {"id":"V1","type":"vsin","pins":[[0,0],[0,4]],"p":{"amp":5,"freq":1000}},
              {"id":"R1","type":"res","pins":[[0,0],[4,0]],"p":{"r":100}},
              {"id":"C1","type":"cap","pins":[[4,0],[4,4]],"p":{"c":1e-6}},
              {"id":"G","type":"gnd","pins":[[0,4]]}],
              "wires":[[0,4,4,4]],"labels":[]}"#).unwrap();
        for t0 in [2.57e-4, 1.003e-3, 3.1e-2] {
            let mut l = Live::new(&c).unwrap();
            l.set_steps_per_ms(1.0);
            l.set_clock(Box::new(|| 0.0));
            l.advance(t0, 1e9);
            let t = l.eng.t;
            assert!(t > 0.0);
            l.restart_in_place().unwrap();
            assert_eq!(l.eng.t, t);
            assert_eq!(l.eng.times, [t; 4], "restart at {t:e}");
            for _ in 0..8 {
                l.eng.step().unwrap();
            }
        }
    }

    /// An RC step with the live step of 1 us and a Setup's simulate block.
    fn rc_doc(sim: &str) -> Circuit {
        crate::load(&format!(
            r#"{{"bsc":1,"sim":{{"dt":1e-6,{sim}}},"parts":[
              {{"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{{"v":5}}}},
              {{"id":"R1","type":"res","pins":[[0,0],[4,0]],"p":{{"r":1000}}}},
              {{"id":"C1","type":"cap","pins":[[4,0],[4,4]],"p":{{"c":1e-6}}}},
              {{"id":"G","type":"gnd","pins":[[0,4]]}}],"wires":[[0,4,4,4]]}}"#
        ))
        .unwrap()
    }

    /// The live view steps with the integration method the circuit's Setup names (`sim.simulate.method`), as Simulate
    /// reads it (`Method::from_setup`: trap, gear, be, also trapezoidal / gear2 / euler). Gear and backward Euler used to
    /// be Simulate's alone and the live view ran the trapezoidal rule (D30), so the seven Gear examples parted from
    /// Simulate.
    #[test]
    fn setup_method_is_used_by_the_live_engine() {
        for (m, gear, be) in [
            ("trap", false, false),
            ("trapezoidal", false, false),
            ("gear", true, false),
            ("gear2", true, false),
            ("be", false, true),
            ("euler", false, true),
            ("nonsense", false, false),
        ] {
            let l = Live::new(&rc_doc(&format!(r#""simulate":{{"method":"{m}"}}"#))).unwrap();
            assert_eq!((l.eng.gear2, l.eng.force_be), (gear, be), "Setup method {m}");
        }
        let plain = Live::new(&circuit(10)).unwrap();
        assert!(!plain.eng.gear2 && !plain.eng.force_be, "no Setup method: the trapezoidal rule");
    }

    /// A topology edit rebuilds the live engine and a failed first step after one restarts it in place: both keep the
    /// Setup's integration method (a rebuilt Gear run used to fall back to the trapezoidal rule). A Setup method change
    /// on the fast edit path (same parts and nets) reaches the running engine.
    #[test]
    fn edits_and_restarts_keep_the_setup_method() {
        let parts = r#""parts":[
              {"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":5}},
              {"id":"R1","type":"res","pins":[[0,0],[4,0]],"p":{"r":1000}},
              {"id":"C1","type":"cap","pins":[[4,0],[4,4]],"p":{"c":1e-6}},
              {"id":"R2","type":"res","pins":[[4,0],[8,0]],"p":{"r":1000}},
              {"id":"G","type":"gnd","pins":[[0,4]]},
              {"id":"G2","type":"gnd","pins":[[8,0]]}],"wires":[[0,4,4,4]]"#;
        let mut l = Live::new(&rc_doc(r#""simulate":{"method":"gear"}"#)).unwrap();
        assert!(l.eng.gear2, "Gear from the Setup");
        let load = crate::load(&format!(r#"{{"bsc":1,"sim":{{"dt":1e-6,"simulate":{{"method":"gear"}}}},{parts}}}"#)).unwrap();
        l.edit(&load).unwrap();
        assert!(l.eng.gear2 && !l.eng.force_be, "a rebuilt engine keeps the Setup's Gear method");
        l.advance(1e-5, 1e9);
        l.restart_in_place().unwrap();
        assert!(l.eng.gear2 && !l.eng.force_be, "restart_in_place keeps the Gear method");
        let trap = crate::load(&format!(r#"{{"bsc":1,"sim":{{"dt":1e-6,"simulate":{{"method":"trap"}}}},{parts}}}"#)).unwrap();
        l.edit(&trap).unwrap();
        assert!(!l.eng.gear2 && !l.eng.force_be, "a Setup method change on the fast path reaches the running engine");
    }

    /// D30's note now names only what the live view does not take: a Setup gmin. Gear and backward Euler are used by
    /// both engines, so a Setup that asks for Gear alone gives no note; one that asks for Gear and a gmin names both, and
    /// one that asks for a gmin alone names no method.
    #[test]
    fn setup_note_names_the_gmin_and_the_method_it_is_used_with() {
        assert!(Live::setup_note(&rc_doc(r#""simulate":{"method":"gear"}"#)).is_none(), "Gear is used by the live view");
        assert!(Live::setup_note(&rc_doc(r#""simulate":{"method":"be"}"#)).is_none(), "backward Euler is used by the live view");
        let g = Live::setup_note(&rc_doc(r#""simulate":{"gmin":1e-9}"#)).expect("a gmin note");
        assert_eq!(g.code, "W_LIVE_SETUP");
        assert!(g.message.contains("gmin") && !g.message.contains("method"), "{}", g.message);
        let both = Live::setup_note(&rc_doc(r#""simulate":{"method":"gear","gmin":1e-9}"#)).expect("a gmin note");
        assert!(both.message.contains("Gear") && both.message.contains("gmin"), "{}", both.message);
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn native_ms() -> Option<f64> {
    use std::sync::OnceLock;
    use std::time::Instant;
    static T0: OnceLock<Instant> = OnceLock::new();
    let t0 = T0.get_or_init(Instant::now);
    Some(t0.elapsed().as_secs_f64() * 1e3)
}

#[cfg(target_arch = "wasm32")]
fn native_ms() -> Option<f64> {
    None
}
