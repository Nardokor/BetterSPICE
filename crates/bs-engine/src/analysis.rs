//! Batch analyses used by Simulate (native) and the WASM build.

use crate::math::CrMath as _;
use serde::{Deserialize, Serialize};

use crate::circuit::Circuit;
use crate::diag::{codes, Diag};
use crate::engine::{Engine, Opts};
use crate::matrix::Lu;
use crate::num::C64;
use crate::types::{AcResult, AcSeries, OpResult, Series, Waves};

/// Progress and cancel of the batch transients / DC sweeps running in this process, for the desktop app's progress bar
/// and Cancel button (the Tauri `simulate_progress` / `simulate_cancel` commands). Any thread may poll or cancel.
pub mod run_state {
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
    // std::time::Instant::now panics on wasm32-unknown-unknown (the WASM build runs these analyses too)
    #[cfg(not(target_arch = "wasm32"))]
    use std::time::Instant;
    #[cfg(target_arch = "wasm32")]
    #[derive(Clone, Copy)]
    struct Instant;
    #[cfg(target_arch = "wasm32")]
    impl Instant {
        fn now() -> Instant {
            Instant
        }
        fn elapsed(&self) -> std::time::Duration {
            std::time::Duration::ZERO
        }
    }
    use std::sync::Mutex;

    static ACTIVE: AtomicUsize = AtomicUsize::new(0);
    /// Bumped by [`cancel`]: a run started before the bump is cancelled, one started after it is not. (A single flag,
    /// cleared when the last run ended, also stopped a run started while a cancelled one was still finishing, or
    /// beside a long one: the new run failed with "Simulation cancelled." nobody had asked for.)
    static CANCEL_EPOCH: AtomicU64 = AtomicU64::new(0);
    /// The progress of each run in flight (run id, fraction 0..1) and how many runs of this burst have finished. One
    /// shared value (last writer wins) made two runs at once jump back and forth and show 99.5 % at a quarter of the
    /// long one; the share reported is the mean over every run begun since the process was idle (a finished run
    /// counts as 1), which only falls when a new run begins (more work arrives).
    static FRACS: Mutex<(Vec<(u64, f64)>, usize)> = Mutex::new((Vec::new(), 0));
    static STARTED: Mutex<Option<Instant>> = Mutex::new(None);

    /// The runs of one caller (an owner id, [`owned`]): the app's window and a second tab or an agent run at the same
    /// time, and each window's bar showed the mean of both (it fell from 43 % to 26 % when the other run began) and its
    /// Cancel stopped the other run too (HX2-5). Bookkeeping only: the runs themselves are the same.
    struct Owned {
        owner: u64,
        /// (run id, fraction) of the runs in flight
        runs: Vec<(u64, f64)>,
        /// runs of this burst that have finished (count as 1)
        done: usize,
        started: Instant,
        cancelled: bool,
        /// How many [`owned`] bodies are open on this owner: the record, and with it the `cancelled` flag, lives while
        /// one is (`Run::drop` would forget an idle owner, and a batch spread over a pool loses the cancel in the gap
        /// between two of its runs).
        held: usize,
        /// The steps of a plan the owner's body told ([`plan`]), and how many are done ([`step`]); 0: no plan. A pool
        /// that starts many runs as threads free up counts them, so the share is the runs done over the runs planned:
        /// it only goes up, and it counts runs that report no progress of their own (an AC sweep).
        plan_total: usize,
        plan_done: usize,
    }
    static OWNED: Mutex<Vec<Owned>> = Mutex::new(Vec::new());
    thread_local! {
        /// The owner of the runs begun on this thread ([`owned`]); 0: none (the shared progress and cancel only).
        static OWNER: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    }
    /// The next id [`new_owner`] hands out. The owner ids in use are the app's `runId`s (below `1 << 48`), the M1 task
    /// owners (from 1) and the report builder's (`1 << 62` up), so a call with no owner takes the range between them.
    static NEXT_FREE_OWNER: AtomicU64 = AtomicU64::new(1 << 48);

    /// The owner of the runs begun on this thread ([`owned`]); 0: none.
    pub fn owner_on_this_thread() -> u64 {
        OWNER.with(|o| o.get())
    }
    /// An owner id no other caller of this process uses, for a call that has no owner of its own (it is not an M1 task
    /// worker): its runs stay apart from every other run, so [`cancel_of`] stops them and nothing else.
    pub fn new_owner() -> u64 {
        NEXT_FREE_OWNER.fetch_add(1, Ordering::Relaxed)
    }
    /// Run `body` with the runs it begins on this thread belonging to `owner` (non-zero): [`progress_of`] and
    /// [`cancel_of`] then see only them. The shared [`progress`] and [`cancel`] still count them as before.
    ///
    /// The owner's record lives for the whole body, so a [`cancel_of`] that lands while none of its runs is in flight
    /// still cancels the runs the body begins afterwards: without that, a pool's batch larger than its thread count ran
    /// on after a cancel (the record is forgotten when its last run ends, and the next run started a new, uncancelled
    /// burst).
    pub fn owned<T>(owner: u64, body: impl FnOnce() -> T) -> T {
        struct Back(u64);
        impl Drop for Back {
            fn drop(&mut self) {
                OWNER.with(|o| o.set(self.0));
            }
        }
        let _hold = Hold::new(owner);
        let _back = Back(OWNER.with(|o| o.replace(owner)));
        body()
    }
    /// Keeps `owner`'s record alive for the whole [`owned`] body; see `Owned::held`.
    struct Hold(u64);
    impl Hold {
        fn new(owner: u64) -> Hold {
            if owner != 0 {
                let mut g = OWNED.lock().unwrap_or_else(|e| e.into_inner());
                match g.iter_mut().find(|o| o.owner == owner) {
                    Some(o) => o.held += 1,
                    None => g.push(Owned { owner, runs: Vec::new(), done: 0, started: Instant::now(), cancelled: false, held: 1, plan_total: 0, plan_done: 0 }),
                }
            }
            Hold(owner)
        }
    }
    impl Drop for Hold {
        fn drop(&mut self) {
            if self.0 == 0 {
                return;
            }
            let mut g = OWNED.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(o) = g.iter_mut().find(|o| o.owner == self.0) {
                o.held = o.held.saturating_sub(1);
            }
            g.retain(|o| !o.runs.is_empty() || o.held > 0);
        }
    }
    /// (fraction done 0..1, ms since its first run started) of `owner`'s runs (the mean over the runs it began since it was
    /// idle, a finished one counting 1); None when it has none going.
    pub fn progress_of(owner: u64) -> Option<(f64, u64)> {
        let g = OWNED.lock().unwrap_or_else(|e| e.into_inner());
        let o = g.iter().find(|o| o.owner == owner && (!o.runs.is_empty() || o.plan_total > 0))?;
        if o.plan_total > 0 {
            return Some(((o.plan_done as f64 / o.plan_total as f64).clamp(0.0, 1.0), o.started.elapsed().as_millis() as u64));
        }
        let n = o.runs.len() + o.done;
        let frac = (o.runs.iter().map(|r| r.1).sum::<f64>() + o.done as f64) / n as f64;
        Some((frac.clamp(0.0, 1.0), o.started.elapsed().as_millis() as u64))
    }
    /// `n` more steps are coming for `owner` (the runs of a tolerance analysis, which a pool starts as threads free up):
    /// [`progress_of`] then says the steps done ([`step`]) over the steps planned, those done so far included. No effect
    /// without an open [`owned`] body.
    pub fn plan(owner: u64, n: usize) {
        if owner == 0 {
            return;
        }
        let mut g = OWNED.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(o) = g.iter_mut().find(|o| o.owner == owner) {
            o.plan_total = o.plan_done + n;
        }
    }
    /// One planned step of `owner` is done.
    pub fn step(owner: u64) {
        if owner == 0 {
            return;
        }
        let mut g = OWNED.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(o) = g.iter_mut().find(|o| o.owner == owner) {
            o.plan_done += 1;
        }
    }
    /// Ask `owner`'s runs to stop (and only them). False when it has none going and no [`owned`] body is open.
    pub fn cancel_of(owner: u64) -> bool {
        let mut g = OWNED.lock().unwrap_or_else(|e| e.into_inner());
        match g.iter_mut().find(|o| o.owner == owner && (!o.runs.is_empty() || o.held > 0)) {
            Some(o) => {
                o.cancelled = true;
                true
            }
            None => false,
        }
    }

    /// (fraction done 0..1, ms since the first run started) while a run is going; None when idle.
    pub fn progress() -> Option<(f64, u64)> {
        if ACTIVE.load(Ordering::SeqCst) == 0 {
            return None;
        }
        let ms = STARTED.lock().ok().and_then(|s| *s).map(|t| t.elapsed().as_millis() as u64).unwrap_or(0);
        let g = FRACS.lock().unwrap_or_else(|e| e.into_inner());
        let n = g.0.len() + g.1;
        let frac = if n == 0 { 0.0 } else { (g.0.iter().map(|r| r.1).sum::<f64>() + g.1 as f64) / n as f64 };
        Some((frac.clamp(0.0, 1.0), ms))
    }

    /// Ask the running runs to stop (they return "Simulation cancelled."). False when nothing runs.
    pub fn cancel() -> bool {
        if ACTIVE.load(Ordering::SeqCst) == 0 {
            return false;
        }
        CANCEL_EPOCH.fetch_add(1, Ordering::SeqCst);
        true
    }

    thread_local! {
        /// Called with the progress at each tick of a run on this thread; true stops the run (cancelled). The WASM
        /// build sets it: its worker cannot read `progress` while the run blocks it.
        static HOOK: std::cell::RefCell<Option<Box<dyn FnMut(f64) -> bool>>> = const { std::cell::RefCell::new(None) };
    }
    /// Run `body` with `hook` receiving the progress of the runs it makes on this thread (see `HOOK`).
    pub fn with_hook<T>(hook: impl FnMut(f64) -> bool + 'static, body: impl FnOnce() -> T) -> T {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                HOOK.with(|h| *h.borrow_mut() = None);
            }
        }
        HOOK.with(|h| *h.borrow_mut() = Some(Box::new(hook)));
        let _reset = Reset;
        body()
    }

    /// A look at the transient in flight (the desktop app's plot of the run so far): called once on the run's thread
    /// with the run's id and its result so far, at the next progress tick. Only one run going: with several (a parameter
    /// step) nobody answers and the request waits for the next single run, or for [`unlook`].
    pub type Look = Box<dyn FnOnce(u64, &crate::types::Waves) + Send>;
    static WANT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    /// The looks waiting to be answered, one per owner ([`owned`]; 0: the only run going, [`look`]). One slot made two
    /// callers that look at once (two tabs plotting their runs) drop each other's request (HX2-9).
    static LOOKS: Mutex<Vec<(u64, Look)>> = Mutex::new(Vec::new());
    static NEXT_ID: AtomicU64 = AtomicU64::new(1);
    /// Ask the run in flight for a look (see [`Look`]); replaces a request nobody has answered yet.
    pub fn look(f: Look) {
        look_of(0, f)
    }
    /// [`look`] at the run of `owner`: it answers also while other runs go (the window's plot of its own run froze at
    /// "2.38 ms of 10 ms" while its bar went on to 90 %, as long as a second run went beside it, HX2-5).
    pub fn look_of(owner: u64, f: Look) {
        let mut g = LOOKS.lock().unwrap_or_else(|e| e.into_inner());
        g.retain(|l| l.0 != owner);
        g.push((owner, f));
        WANT.store(true, Ordering::Release);
    }
    /// Drop every unanswered look.
    pub fn unlook() {
        let mut g = LOOKS.lock().unwrap_or_else(|e| e.into_inner());
        g.clear();
        WANT.store(false, Ordering::Release);
    }
    /// Drop the unanswered look of `owner` only.
    pub fn unlook_of(owner: u64) {
        let mut g = LOOKS.lock().unwrap_or_else(|e| e.into_inner());
        g.retain(|l| l.0 != owner);
        WANT.store(!g.is_empty(), Ordering::Release);
    }

    #[doc(hidden)]
    pub struct Run {
        epoch: u64,
        id: u64,
        owner: u64,
    }
    impl Drop for Run {
        fn drop(&mut self) {
            {
                let mut g = FRACS.lock().unwrap_or_else(|e| e.into_inner());
                g.0.retain(|r| r.0 != self.id);
                g.1 += 1;
            }
            if self.owner != 0 {
                let mut g = OWNED.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(o) = g.iter_mut().find(|o| o.owner == self.owner) {
                    o.runs.retain(|r| r.0 != self.id);
                    o.done += 1;
                }
                // an owner with nothing going and no open `owned` body is forgotten: its next run starts a new burst
                // (and is not cancelled)
                g.retain(|o| !o.runs.is_empty() || o.held > 0);
            }
            ACTIVE.fetch_sub(1, Ordering::SeqCst);
        }
    }
    #[doc(hidden)]
    pub fn begin() -> Run {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        if ACTIVE.fetch_add(1, Ordering::SeqCst) == 0 {
            *FRACS.lock().unwrap_or_else(|e| e.into_inner()) = (Vec::new(), 0);
            if let Ok(mut s) = STARTED.lock() {
                *s = Some(Instant::now());
            }
        }
        FRACS.lock().unwrap_or_else(|e| e.into_inner()).0.push((id, 0.0));
        let owner = OWNER.with(|o| o.get());
        if owner != 0 {
            let mut g = OWNED.lock().unwrap_or_else(|e| e.into_inner());
            match g.iter_mut().find(|o| o.owner == owner) {
                Some(o) => o.runs.push((id, 0.0)),
                None => g.push(Owned { owner, runs: vec![(id, 0.0)], done: 0, started: Instant::now(), cancelled: false, held: 0, plan_total: 0, plan_done: 0 }),
            }
        }
        Run { epoch: CANCEL_EPOCH.load(Ordering::SeqCst), id, owner }
    }
    impl Run {
        /// Report the progress; true when this run has been cancelled.
        pub fn tick(&self, frac: f64) -> bool {
            let frac = frac.clamp(0.0, 1.0);
            {
                let mut g = FRACS.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(r) = g.0.iter_mut().find(|r| r.0 == self.id) {
                    r.1 = frac;
                }
            }
            let mut mine = false;
            if self.owner != 0 {
                let mut g = OWNED.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(o) = g.iter_mut().find(|o| o.owner == self.owner) {
                    if let Some(r) = o.runs.iter_mut().find(|r| r.0 == self.id) {
                        r.1 = frac;
                    }
                    mine = o.cancelled;
                }
            }
            let stop = HOOK.with(|h| h.try_borrow_mut().ok().and_then(|mut h| h.as_mut().map(|f| f(frac))).unwrap_or(false));
            stop || mine || CANCEL_EPOCH.load(Ordering::SeqCst) != self.epoch
        }
        /// Answer a [`look`] (one relaxed load when nobody asks; called at the progress ticks of a transient).
        #[inline]
        pub(crate) fn serve(&self, w: &crate::types::Waves) {
            if WANT.load(Ordering::Relaxed) {
                self.serve_now(w);
            }
        }
        /// Whether a [`look`] waits to be answered (the recording thread of a transient brings the run up to date first).
        #[inline]
        pub(crate) fn wanted(&self) -> bool {
            WANT.load(Ordering::Relaxed)
        }
        #[cold]
        fn serve_now(&self, w: &crate::types::Waves) {
            // the look of this run's owner, else (the only run going) one asked with no owner
            let f = {
                let mut g = LOOKS.lock().unwrap_or_else(|e| e.into_inner());
                let k = g.iter().position(|l| l.0 != 0 && l.0 == self.owner).or_else(|| if ACTIVE.load(Ordering::SeqCst) == 1 { g.iter().position(|l| l.0 == 0) } else { None });
                let f = k.map(|k| g.remove(k).1);
                WANT.store(!g.is_empty(), Ordering::Release);
                f
            };
            if let Some(f) = f {
                f(self.id, w);
            }
        }
    }
    #[cfg(test)]
    mod owner_look_tests {
        use super::*;
        /// A look asked for one owner's run is answered by that run while another owner's run goes beside it (HX2-5).
        #[test]
        fn look_of_is_answered_by_its_owners_run_only() {
            let a = owned(41, begin);
            let b = owned(42, begin);
            let (tx, rx) = std::sync::mpsc::channel();
            look_of(41, Box::new(move |id, _| {
                let _ = tx.send(id);
            }));
            let w = crate::types::Waves::default();
            b.serve(&w);
            assert!(rx.try_recv().is_err(), "another owner's run does not answer");
            a.serve(&w);
            assert_eq!(rx.try_recv().ok(), Some(a.id), "its own run answers, two runs going");
            // (only this test's look: the tests of this module run side by side)
            unlook_of(41);
            drop(a);
            drop(b);
        }
        /// Two owners looking at once each get their own run's answer: one slot made the second look drop the first (HX2-9).
        #[test]
        fn two_owners_looking_at_once_each_get_an_answer() {
            let a = owned(51, begin);
            let b = owned(52, begin);
            let (ta, ra) = std::sync::mpsc::channel();
            let (tb, rb) = std::sync::mpsc::channel();
            look_of(51, Box::new(move |id, _| {
                let _ = ta.send(id);
            }));
            look_of(52, Box::new(move |id, _| {
                let _ = tb.send(id);
            }));
            let w = crate::types::Waves::default();
            a.serve(&w);
            b.serve(&w);
            assert_eq!(ra.try_recv().ok(), Some(a.id), "owner 51 answered by its run");
            assert_eq!(rb.try_recv().ok(), Some(b.id), "owner 52 answered by its run");
            // dropping one owner's look leaves the other's
            look_of(51, Box::new(|_, _| {}));
            look_of(52, Box::new(|_, _| {}));
            unlook_of(51);
            assert!(LOOKS.lock().unwrap().iter().all(|l| l.0 != 51) && LOOKS.lock().unwrap().iter().any(|l| l.0 == 52));
            unlook_of(52);
            drop(a);
            drop(b);
        }
    }
    #[cfg(test)]
    mod owner_hold_tests {
        use super::*;
        /// A cancel that lands while none of an owner's runs is in flight still stops the runs the owner's body begins
        /// afterwards: the record lives for the whole `owned` body, so the rest of a batch spread over a pool cannot
        /// start a fresh, uncancelled burst after the last stopped run let the owner be forgotten.
        #[test]
        fn a_cancel_inside_the_owner_body_stops_the_runs_begun_after_it() {
            let owner = new_owner();
            let late = owned(owner, || {
                let first = begin();
                assert!(!first.tick(0.1), "a run before the cancel goes on");
                assert!(cancel_of(owner), "the owner has a run in flight");
                assert!(first.tick(0.1), "the run in flight stops");
                drop(first); // the last run ends: without the hold the owner is forgotten here
                assert!(cancel_of(owner), "the owner's body is still open");
                let late = begin();
                assert!(late.tick(0.0), "a run begun after the cancel, inside the same body, is cancelled too");
                late
            });
            drop(late);
            assert!(!cancel_of(owner), "an idle owner is forgotten when its body ends");
            let later = owned(owner, begin);
            assert!(!later.tick(0.0), "a later body of the same owner is not cancelled by the old request");
            drop(later);
            assert!(progress_of(owner).is_none() && !cancel_of(owner), "idle again");
        }
    }
    #[cfg(test)]
    mod owner_plan_tests {
        use super::*;
        /// A body that told its plan: the share is the steps done over the steps planned, whether or not its runs report
        /// progress, and it only goes up.
        #[test]
        fn a_planned_burst_counts_the_steps_done() {
            let owner = new_owner();
            owned(owner, || {
                assert!(progress_of(owner).is_none(), "nothing going, no plan");
                plan(owner, 4);
                assert_eq!(progress_of(owner).map(|p| p.0), Some(0.0), "a plan with nothing done says 0");
                step(owner);
                assert_eq!(progress_of(owner).map(|p| p.0), Some(0.25));
                // a run in flight does not change the count
                let a = begin();
                a.tick(0.9);
                assert_eq!(progress_of(owner).map(|p| p.0), Some(0.25));
                drop(a);
                step(owner);
                step(owner);
                // more steps are told later (a second phase): counted against all of them
                plan(owner, 2);
                assert_eq!(progress_of(owner).map(|p| p.0), Some(3.0 / 5.0));
                step(owner);
                step(owner);
                assert_eq!(progress_of(owner).map(|p| p.0), Some(1.0));
                step(0);
                plan(0, 3);
            });
            assert!(progress_of(owner).is_none(), "forgotten when the body ends");
        }
    }
    pub(crate) fn cancelled() -> Vec<crate::diag::Diag> {
        vec![crate::diag::Diag::error(crate::diag::codes::E_PARAM, "Simulation cancelled.", "Press Simulate to run it again.")]
    }
}

/// Integration method for the transient.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Method {
    /// Trapezoidal with backward-Euler restarts (ngspice default).
    #[default]
    Trap,
    /// Backward Euler only (heavily damped, first order).
    Euler,
    /// Gear-2 (variable-step BDF2, second order, damps ringing), with backward-Euler restarts at breakpoints.
    Gear,
}

impl Method {
    /// The method a Setup (F6) value names: `trap`, `gear` or `be` (also `euler`). `gear` is second-order Gear (BDF2,
    /// as in ngspice, with backward-Euler restarts at breakpoints), `be` first-order backward Euler.
    pub fn from_setup(s: &str) -> Option<Method> {
        match s.trim().to_ascii_lowercase().as_str() {
            "trap" | "trapezoidal" => Some(Method::Trap),
            "gear" | "gear2" => Some(Method::Gear),
            "be" | "euler" => Some(Method::Euler),
            _ => None,
        }
    }
}

/// Solver settings (defaults match ngspice).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct SimOptions {
    pub reltol: f64,
    pub vntol: f64,
    pub abstol: f64,
    pub chgtol: f64,
    pub trtol: f64,
    pub gmin: f64,
    /// DC Newton iteration limit (itl1).
    pub itl_dc: u32,
    /// Transient Newton iteration limit per step (itl4).
    pub itl_tran: u32,
    pub method: Method,
    /// Smallest time step before E_TIMESTEP (s).
    pub hmin: f64,
    /// Transient output: keep at most about this many points (0 = every accepted step).
    pub max_points: usize,
    /// The convergence doctor may retry a run that failed to converge (default on). It only ever runs after a failure.
    pub rescue: bool,
    /// Slow, fine DC solve (see `Opts::patient`); set by the doctor.
    pub patient: bool,
    /// The operating point from a short transient (see `Opts::from_rest`); set by the doctor.
    pub from_rest: bool,
    /// The DC solve goes on after a singular matrix (see `Opts::past_singular`); set by the doctor.
    pub past_singular: bool,
    /// The trapezoidal ringing guard (`Engine::ring_guard`): a few Gear-2 steps where the trapezoidal rule rings. On by
    /// default; off only for a comparison with the plain trapezoidal rule.
    pub trap_guard: bool,
    /// The Newton predictor (`Engine::predictor`): off by default, so results are the exact path's. `bspice verify`
    /// never sets it.
    pub predictor: bool,
}

impl Default for SimOptions {
    fn default() -> SimOptions {
        let o = Opts::default();
        SimOptions {
            reltol: o.reltol,
            vntol: o.vntol,
            abstol: o.abstol,
            chgtol: o.chgtol,
            trtol: o.trtol,
            gmin: o.gmin,
            itl_dc: o.itl_dc,
            itl_tran: o.itl_tran,
            method: Method::Trap,
            hmin: o.hmin,
            max_points: 0,
            rescue: true,
            patient: false,
            from_rest: false,
            past_singular: false,
            trap_guard: true,
            predictor: false,
        }
    }
}

impl SimOptions {
    /// The defaults with the integration method the circuit's Setup names (`sim.simulate.method`), if any.
    pub fn for_circuit(c: &Circuit) -> SimOptions {
        let mut o = SimOptions::default();
        if let Some(m) = c.file.sim.simulate.as_ref().and_then(|s| s.extra.get("method")).and_then(|v| v.as_str()).and_then(Method::from_setup) {
            o.method = m;
        }
        // `sim.simulate.gmin`: the minimum conductance from every node to ground (what "Fix convergence" may set)
        if let Some(g) = c.file.sim.simulate.as_ref().and_then(|s| s.extra.get("gmin")).and_then(|v| v.as_f64()).filter(|g| g.is_finite() && *g > 0.0) {
            o.gmin = g;
        }
        o
    }

    pub(crate) fn apply(&self, e: &mut Engine) {
        e.opts = Opts {
            reltol: self.reltol,
            vntol: self.vntol,
            abstol: self.abstol,
            chgtol: self.chgtol,
            trtol: self.trtol,
            gmin: self.gmin,
            itl_dc: self.itl_dc,
            itl_tran: self.itl_tran,
            hmin: self.hmin,
            patient: self.patient,
            from_rest: self.from_rest,
            past_singular: self.past_singular,
        };
        e.force_be = self.method == Method::Euler;
        e.gear2 = self.method == Method::Gear;
        e.ring_guard = self.trap_guard;
        e.predictor = self.predictor;
    }
}

fn engine(c: &Circuit, o: &SimOptions) -> Result<Engine, Vec<Diag>> {
    engine_for(c, o)
}

/// A checked engine for `c` with the options applied (noise and pole-zero analyses build theirs here too).
pub(crate) fn engine_for(c: &Circuit, o: &SimOptions) -> Result<Engine, Vec<Diag>> {
    // a circuit the loader checked (from_file) carries that verdict: the same suite runs only for a circuit built without
    // it (netlist alone, an edited copy), whose result is the one it always gave
    if !c.checked {
        let d = crate::checks::check(c);
        if crate::diag::has_errors(&d) {
            return Err(d);
        }
    }
    let mut e = Engine::new(c)?;
    o.apply(&mut e);
    Ok(e)
}

/// Current series names per part pin: "I(R1)" for two-pin parts (into pin 1), else "I(Q1.c)".
pub(crate) fn current_names(c: &Circuit) -> Vec<(usize, usize, String)> {
    let mut v = Vec::new();
    for (i, p) in c.parts.iter().enumerate() {
        if p.kind == "gnd" {
            continue;
        }
        if p.pins.len() == 2 {
            v.push((i, 0, format!("I({})", p.id)));
        } else {
            for k in 0..p.pins.len() {
                v.push((i, k, format!("I({}.{})", p.id, crate::params::pin_name_of(p, k))));
            }
        }
    }
    v
}

/// DC operating point.
pub fn op(c: &Circuit) -> Result<OpResult, Vec<Diag>> {
    op_with(c, &SimOptions::default())
}

pub fn op_with(c: &Circuit, o: &SimOptions) -> Result<OpResult, Vec<Diag>> {
    let secs = crate::doctor::stopwatch();
    let w0 = crate::doctor::dc_work();
    let first = op_once(c, o);
    let took = secs();
    let Err(errs) = first else { return first };
    if !o.rescue || !crate::doctor::is_convergence_failure(&errs) {
        return Err(crate::checks::explain_singular(c, errs));
    }
    let mut tried: Vec<String> = Vec::new();
    let budget = crate::doctor::Budget::with_work(took, crate::doctor::dc_work() - w0);
    for r in crate::doctor::rungs(o, 0.0, false) {
        if budget.spent() {
            break;
        }
        match op_once(c, &r.opts) {
            Ok(mut res) => {
                res.diags.insert(0, crate::doctor::success(c, &errs, &r, 0.0));
                return Ok(res);
            }
            Err(e) if crate::doctor::is_convergence_failure(&e) => tried.push(r.words.to_string()),
            Err(_) => break,
        }
    }
    let mut out = errs;
    if !tried.is_empty() {
        out.push(crate::doctor::failure(c, &out, &tried));
    }
    Err(crate::checks::explain_singular(c, out))
}

fn op_once(c: &Circuit, o: &SimOptions) -> Result<OpResult, Vec<Diag>> {
    let mut e = engine(c, o)?;
    let method = e.op_in(c).map_err(|d| vec![d])?;
    let pin_i = e.pin_currents();
    if let Some(d) = e.nonfinite_diag(&pin_i) {
        return Err(vec![d]);
    }
    leakage_note(c, &mut e);
    let mut buf = Vec::new();
    let readouts = crate::readouts::from_names(c, &e.readout_names())
        .into_iter()
        .map(|(pi, slot, name, unit)| {
            e.readouts_of(pi, &mut buf);
            crate::types::Readout { name, unit: unit.to_string(), value: buf.get(slot).map_or(f64::NAN, |x| x.1) }
        })
        .collect();
    let mut res = OpResult {
        node_v: e.node_v(),
        net_names: c.nets.iter().map(|n| n.name.clone()).collect(),
        part_ids: c.parts.iter().map(|p| p.id.clone()).collect(),
        power: e.powers(&pin_i),
        pin_i,
        iters: e.total_iters as u32,
        method: method.to_string(),
        diags: std::mem::take(&mut e.diags),
        readouts,
    };
    let st = crate::stress::check_op(c, &res);
    res.diags.extend(st);
    Ok(res)
}

/// Add `W_LEAKAGE_NODE` warnings for nodes the operating point leaves to leakage alone (see `checks::weak_nodes`).
fn leakage_note(c: &Circuit, e: &mut Engine) {
    let weak = crate::checks::weak_nodes(c, e, crate::checks::LEAKAGE_G);
    if !weak.is_empty() {
        let v = e.node_v();
        let d = crate::checks::leakage_diags(c, &weak, &v);
        e.diags.extend(d);
    }
}

/// True when a capacitor or inductor has `ic`: the transient then starts like
/// ngspice `.tran ... uic` (no operating point, see `Engine::uic_start`).
pub fn needs_uic(c: &Circuit) -> bool {
    c.parts.iter().any(|p| matches!(p.kind.as_str(), "cap" | "ind") && p.has("ic"))
}

/// Most time steps one transient may need (stop time / smallest step limit); beyond it the run is refused.
pub const MAX_TRAN_STEPS: f64 = 5e8;
/// Most bytes a transient's recording reserves before its first step (beyond it, the columns grow as the run goes).
const REC_RESERVE: usize = 1 << 30;

/// Transient from 0 to `stop` with steps no larger than `max_step`.
pub fn tran(c: &Circuit, stop: f64, max_step: f64) -> Result<Waves, Vec<Diag>> {
    tran_with(c, stop, max_step, &SimOptions::for_circuit(c))
}

pub fn tran_with(c: &Circuit, stop: f64, max_step: f64, o: &SimOptions) -> Result<Waves, Vec<Diag>> {
    tran_keep(c, stop, max_step, o, None)
}

/// Names of the transient / DC sweep series in order: V(net) for every net but ground, then the pin currents, then
/// every part's readouts (`@M1[rpm]`, crate::readouts).
pub fn series_names(c: &Circuit) -> Vec<String> {
    let mut v: Vec<String> = (1..c.nets.len()).map(|n| format!("V({})", c.nets[n].name)).collect();
    v.extend(current_names(c).into_iter().map(|(_, _, name)| name));
    v.extend(crate::readouts::series(c).into_iter().map(|(_, _, name, _)| name));
    v
}

/// The readouts a recording keeps, grouped by part: (part index, [(slot, series index)]); `base` is the index of the
/// first readout series, `kept` says which series the run records.
fn kept_readouts(ro: &[(usize, usize, String, &'static str)], base: usize, kept: impl Fn(usize) -> bool) -> Vec<(usize, Vec<(usize, usize)>)> {
    let mut out: Vec<(usize, Vec<(usize, usize)>)> = Vec::new();
    for (j, (pi, slot, _, _)) in ro.iter().enumerate() {
        if !kept(base + j) {
            continue;
        }
        match out.last_mut() {
            Some((p, v)) if *p == *pi => v.push((*slot, base + j)),
            _ => out.push((*pi, vec![(*slot, base + j)])),
        }
    }
    out
}

/// `tran_with` recording only the series with `keep[k]` set (index as in `series_names`; the others stay empty): a
/// long run of a big circuit then holds just the signals asked for (the WASM `tranPick`).
pub fn tran_keep(c: &Circuit, stop: f64, max_step: f64, o: &SimOptions, keep: Option<&[bool]>) -> Result<Waves, Vec<Diag>> {
    tran_thin(c, stop, max_step, o, keep, 0).map(|(w, _)| w)
}

/// `tran_keep`, plus (`buckets` > 0) every series of the run at a coarse spacing: the run is cut into `buckets` equal
/// time slices and each slice keeps two points, at its first and last time step, holding the lowest and the highest
/// value the series had in that slice, in the order they came (peak detect, as on a scope: a spike shorter than a slice
/// is still drawn). The second Waves is that copy, with its own time axis: "All signals" of a run too long to hold every
/// signal at every step.
pub fn tran_thin(c: &Circuit, stop: f64, max_step: f64, o: &SimOptions, keep: Option<&[bool]>, buckets: usize) -> Result<(Waves, Option<Waves>), Vec<Diag>> {
    let secs = crate::doctor::stopwatch();
    let w0 = crate::doctor::dc_work();
    let first = tran_once(c, stop, max_step, o, keep, buckets);
    let took = secs();
    // the convergence doctor runs only after a failure: a run that converges is never touched
    let Err(errs) = first else { return first };
    let first_work = crate::doctor::dc_work() - w0;
    if !o.rescue || !crate::doctor::is_convergence_failure(&errs) {
        return Err(crate::checks::explain_singular(c, errs));
    }
    let ms = if max_step > 0.0 { max_step } else { stop / 50.0 };
    let mut tried: Vec<String> = Vec::new();
    let budget = crate::doctor::Budget::with_work(took, first_work);
    for r in crate::doctor::rungs(o, ms, true) {
        if budget.spent() {
            break;
        }
        // a smaller maximum step multiplies the work: not for a run that is already long (it would also hold ten times the
        // points in memory)
        if r.max_step < ms && stop / r.max_step > 2e5 {
            continue;
        }
        match tran_once(c, stop, r.max_step, &r.opts, keep, buckets) {
            Ok((mut w, thin)) => {
                w.diags.insert(0, crate::doctor::success(c, &errs, &r, ms));
                return Ok((w, thin));
            }
            Err(e) if crate::doctor::is_convergence_failure(&e) => tried.push(r.words.to_string()),
            // another kind of failure (cancelled, a bad value) ends the ladder with the first error
            Err(_) => break,
        }
    }
    let mut out = errs;
    if !tried.is_empty() {
        out.push(crate::doctor::failure(c, &out, &tried));
    }
    Err(crate::checks::explain_singular(c, out))
}

fn tran_once(c: &Circuit, stop: f64, max_step: f64, o: &SimOptions, keep: Option<&[bool]>, buckets: usize) -> Result<(Waves, Option<Waves>), Vec<Diag>> {
    let kept = |k: usize| keep.is_none_or(|m| m.get(k).copied().unwrap_or(false));
    if !stop.is_finite() || stop <= 0.0 {
        return Err(vec![Diag::error(codes::E_PARAM, format!("Transient stop time {stop} must be a finite number > 0."), "Set a positive, finite stop time.")]);
    }
    let run = run_state::begin();
    let mut e = engine(c, o)?;
    let ms = if max_step > 0.0 { max_step } else { stop / 50.0 };
    // a step floor (user max step, or a source / block asking for a tiny one) that cannot be
    // reached in any practical time: say so instead of stepping for hours
    let (dev_ms, who) = e.device_max_step();
    let floor = ms.min(dev_ms);
    let need = stop / floor;
    if !(need <= MAX_TRAN_STEPS) {
        let (what, fix) = match who {
            Some(id) if dev_ms < ms => (
                format!("{id} limits the time step to {}", crate::diag::eng(dev_ms, "s")),
                format!("Lower the frequency or the speed of {id}, or shorten the stop time."),
            ),
            _ => (format!("the maximum step is {}", crate::diag::eng(ms, "s")), "Raise the maximum step or shorten the stop time.".to_string()),
        };
        return Err(vec![Diag::error(
            codes::E_PARAM,
            format!("A transient to {} needs at least {need:.3e} time steps ({what}). The limit is {MAX_TRAN_STEPS:.0e}.", crate::diag::eng(stop, "s")),
            fix,
        )]);
    }
    if needs_uic(c) {
        e.uic_start();
    } else {
        e.op_in(c).map_err(|d| vec![d])?;
        // the leakage check linearises the circuit, which can disturb the device state a transient starts from:
        // it runs on a second engine's operating point
        if let Ok(mut e2) = engine(c, o) {
            if e2.op_in(c).is_ok() {
                leakage_note(c, &mut e2);
                let ds: Vec<Diag> = e2.diags.drain(..).filter(|d| d.code == crate::checks::W_LEAKAGE_NODE).collect();
                e.diags.extend(ds);
            }
        }
    }
    e.stop_bp = stop;
    e.start_tran_until(ms, stop);
    let cur = current_names(c);
    let nn = c.nets.len();
    // the parts' readouts (a motor's speed, a relay's armature), after the currents
    let ro = crate::readouts::from_names(c, &e.readout_names());
    let ro_base = nn - 1 + cur.len();
    let mut w = Waves { x_name: "time".into(), ..Waves::default() };
    for n in 1..nn {
        w.series.push(Series { name: format!("V({})", c.nets[n].name), unit: "V".into(), values: vec![] });
    }
    for (_, _, name) in &cur {
        w.series.push(Series { name: name.clone(), unit: "A".into(), values: vec![] });
    }
    for (_, _, name, unit) in &ro {
        w.series.push(Series { name: name.clone(), unit: unit.to_string(), values: vec![] });
    }
    let ro_kept = kept_readouts(&ro, ro_base, kept);
    let ro_buf = std::cell::RefCell::new(Vec::<(&'static str, f64)>::new());
    let mut pin_i: Vec<Vec<f64>> = Vec::new();
    // The recording's storage, sized up front: a run keeps at least stop / step points (every step without a point
    // limit), and columns that grow by doubling hold up to twice their numbers (a run just past a power of two points;
    // three times for the column being moved). Past the estimate they grow together to what the run's pace so far
    // predicts, at least an eighth. Storage only: the numbers recorded are the same.
    let kept_cols = 1 + (0..ro_base + ro.len()).filter(|&k| kept(k)).count();
    let est = {
        // (a few per cent over: breakpoints and edges add steps shorter than the maximum; the class-D run is 2.5 % over)
        let pts = (stop / floor).ceil() * 1.05 + 1024.0;
        let pts = if o.max_points > 1 { pts.min(o.max_points as f64 + 2.0) } else { pts };
        pts.min((REC_RESERVE / (8 * kept_cols)) as f64).max(16.0) as usize
    };
    let reserve = |w: &mut Waves, t: f64| {
        let n = w.t.len();
        if n < w.t.capacity() {
            return;
        }
        let target = if n == 0 {
            est
        } else {
            let pace = if t > 0.0 { n as f64 * (stop / t) * 1.0625 } else { 0.0 };
            (pace.min(4.0 * n as f64) as usize).max(n + n / 8 + 1024)
        };
        w.t.reserve_exact(target - n);
        for (k, s) in w.series.iter_mut().enumerate() {
            if kept(k) {
                s.values.reserve_exact(target - s.values.len().min(target));
            }
        }
    };
    // a point as the recording keeps it: t, then every kept series in order
    let row = |e: &Engine, pin_i: &[Vec<f64>], buf: &mut Vec<f64>| {
        buf.push(e.t);
        for n in 1..nn {
            if kept(n - 1) {
                buf.push(e.x[n]);
            }
        }
        for (k, (pi, pin, _)) in cur.iter().enumerate() {
            if kept(nn - 1 + k) {
                buf.push(pin_i[*pi][*pin]);
            }
        }
        let mut rb = ro_buf.borrow_mut();
        for (pi, slots) in &ro_kept {
            e.readouts_of(*pi, &mut rb);
            for (slot, _) in slots {
                buf.push(rb.get(*slot).map_or(f64::NAN, |x| x.1));
            }
        }
    };
    let record = |e: &Engine, sink: &mut Sink, pin_i: &mut Vec<Vec<f64>>| -> Result<(), Vec<Diag>> {
        e.pin_currents_into(pin_i);
        if let Some(d) = e.nonfinite_diag(pin_i) {
            return Err(vec![d]);
        }
        match sink {
            Sink::Here(w) => {
                reserve(w, e.t);
                w.t.push(e.t);
                for n in 1..nn {
                    if kept(n - 1) {
                        w.series[n - 1].values.push(e.x[n]);
                    }
                }
                for (k, (pi, pin, _)) in cur.iter().enumerate() {
                    if kept(nn - 1 + k) {
                        w.series[nn - 1 + k].values.push(pin_i[*pi][*pin]);
                    }
                }
                let mut rb = ro_buf.borrow_mut();
                for (pi, slots) in &ro_kept {
                    e.readouts_of(*pi, &mut rb);
                    for (slot, k) in slots {
                        w.series[*k].values.push(rb.get(*slot).map_or(f64::NAN, |x| x.1));
                    }
                }
            }
            Sink::There(f) => {
                row(e, pin_i, &mut f.buf);
                if f.buf.len() + kept_cols > f.buf.capacity() {
                    f.send();
                }
            }
        }
        Ok(())
    };
    let mut thin = (buckets > 0).then(|| Thin::new(&w, stop / buckets as f64));
    // A wide recording (a big board keeps a thousand values per point) grows its columns on a second thread: the
    // solver only appends each point to a block, one sequential write per value, and the thread moves the blocks into
    // the columns in the order they came. The same numbers in the same places. A look at the run in progress first
    // waits until every block sent so far is in.
    let threaded = !cfg!(target_arch = "wasm32") && kept_cols >= REC_THREAD_MIN && crate::threads::get() >= 2 && !crate::threads::in_batch();
    let w_cell = std::sync::Mutex::new(std::mem::take(&mut w));
    let recorded = std::sync::atomic::AtomicUsize::new(0);
    let looped = std::thread::scope(|s| -> Result<u64, Vec<Diag>> {
        let mut feed = None;
        if threaded {
            let (tx, rx) = std::sync::mpsc::channel::<Vec<f64>>();
            let (free_tx, free) = std::sync::mpsc::channel::<Vec<f64>>();
            let (cell, done) = (&w_cell, &recorded);
            let idx: Vec<usize> = (0..ro_base + ro.len()).filter(|&k| kept(k)).collect();
            let fill = move || {
                while let Ok(mut b) = rx.recv() {
                    {
                        let mut w = cell.lock().unwrap_or_else(|e| e.into_inner());
                        for r in b.chunks_exact(kept_cols) {
                            reserve(&mut w, r[0]);
                            w.t.push(r[0]);
                            for (&k, &v) in idx.iter().zip(&r[1..]) {
                                w.series[k].values.push(v);
                            }
                        }
                    }
                    done.fetch_add(1, std::sync::atomic::Ordering::Release);
                    b.clear();
                    let _ = free_tx.send(b);
                }
            };
            // (no thread to be had: the recording stays in place)
            if let Ok(th) = std::thread::Builder::new().name("bs-record".into()).spawn_scoped(s, fill) {
                let block = (REC_BLOCK / kept_cols).max(1) * kept_cols;
                feed = Some(Feed { tx: Some(tx), free, buf: Vec::with_capacity(block), block, sent: 0, done: &recorded, w: &w_cell, th });
            }
        }
        let mut here;
        let mut sink = match feed {
            Some(f) => Sink::There(f),
            None => {
                here = w_cell.lock().unwrap_or_else(|e| e.into_inner());
                Sink::Here(&mut *here)
            }
        };
        // with uic (ic on a cap / inductor) there is no t = 0 solution, like ngspice: the first
        // point is the first time step
        if !needs_uic(c) {
            record(&e, &mut sink, &mut pin_i)?;
            if let Some(th) = thin.as_mut() {
                th.add(&e, nn, &cur, &pin_i, &ro);
            }
        }
        let tol = stop * 1e-12;
        let spacing = if o.max_points > 1 { stop / o.max_points as f64 } else { 0.0 };
        let mut next_rec = spacing;
        // progress watch: every million steps, how far did time move? A part that asks for a breakpoint
        // every few femtoseconds (or a step that small) would otherwise run for hours without an error
        let (mut n_steps, mut t_mark) = (0u64, e.t);
        let mut rej_mark = e.rejected;
        while e.t < stop - tol {
            if let Err(d) = e.step() {
                let mut ds = vec![d];
                ds.extend(std::mem::take(&mut e.diags));
                return Err(ds);
            }
            n_steps += 1;
            if n_steps % 256 == 0 {
                if run.tick(e.t / stop) {
                    return Err(run_state::cancelled());
                }
                sink.serve(&run);
            }
            if n_steps % 1_000_000 == 0 {
                let per_step = (e.t - t_mark) / 1e6;
                let left = (stop - e.t) / per_step.max(f64::MIN_POSITIVE);
                if left > MAX_TRAN_STEPS {
                    // steps that Newton keeps failing (a twentieth or more of them turned down, the last failure at a part):
                    // that part holds the steps down, not the source with the nearest breakpoint
                    let newton: Vec<String> = if (e.rejected - rej_mark) * 20 >= 1_000_000 {
                        e.last_fail_devs.iter().filter_map(|&i| e.parts.get(i).map(|p| p.id.clone())).collect()
                    } else {
                        Vec::new()
                    };
                    if !newton.is_empty() {
                        let w = newton.join(", ");
                        return Err(vec![Diag::error(
                            codes::E_TIMESTEP,
                            format!(
                                "Time advances only {} per step at t = {}, about {left:.1e} more steps to {}. Newton keeps failing at {w}.",
                                crate::diag::eng(per_step, "s"),
                                crate::diag::eng(e.t, "s"),
                                crate::diag::eng(stop, "s"),
                            ),
                            format!("Check {w}. Loosen reltol, or add series resistance or slower edges at its pins."),
                        )
                        .with_parts(newton.into_iter())
                        .at_time(e.t)]);
                    }
                    let who = e.stepping_limiter().map(str::to_string);
                    return Err(vec![Diag::error(
                        codes::E_TIMESTEP,
                        format!(
                            "Time advances only {} per step at t = {} (about {left:.1e} more steps to reach {}){}.",
                            crate::diag::eng(per_step, "s"),
                            crate::diag::eng(e.t, "s"),
                            crate::diag::eng(stop, "s"),
                            who.as_ref().map(|w| format!(", {w} keeps the steps this short")).unwrap_or_default()
                        ),
                        match &who {
                            Some(w) => format!("Lower the frequency or the edge rate of {w}, or shorten the stop time."),
                            None => "Raise the maximum step or shorten the stop time.".to_string(),
                        },
                    )
                    .with_parts(who.into_iter())
                    .at_time(e.t)]);
                }
                t_mark = e.t;
                rej_mark = e.rejected;
            }
            if e.t >= next_rec || e.t >= stop - tol {
                record(&e, &mut sink, &mut pin_i)?;
                next_rec = e.t + spacing;
                if let Some(th) = thin.as_mut() {
                    th.add(&e, nn, &cur, &pin_i, &ro);
                }
            } else if let Some(th) = thin.as_mut() {
                e.pin_currents_into(&mut pin_i);
                th.add(&e, nn, &cur, &pin_i, &ro);
            }
            if e.diags.iter().any(|d| d.is_error()) {
                return Err(std::mem::take(&mut e.diags));
            }
        }
        if let Sink::There(f) = &mut sink {
            f.send();
            f.tx = None;
        }
        Ok(n_steps)
    });
    let mut w = w_cell.into_inner().unwrap_or_else(|e| e.into_inner());
    let n_steps = looped?;
    // (a run that kept fewer points than reserved gives the rest back)
    for v in std::iter::once(&mut w.t).chain(w.series.iter_mut().map(|s| &mut s.values)) {
        if v.capacity() > v.len() + v.len() / 16 + 1024 {
            v.shrink_to_fit();
        }
    }
    w.diags = std::mem::take(&mut e.diags);
    // the ringing guard's note: where the trapezoidal rule rang and how many steps ran in Gear
    if let Some(d) = e.ring_note(n_steps) {
        w.diags.push(d);
    }
    // the Newton predictor's note: where its start failed and the exact start took over
    if let Some(d) = e.pred_note() {
        w.diags.push(d);
    }
    let st = crate::stress::check_waves(c, &w);
    w.diags.extend(st);
    // every accepted point was kept and the trapezoidal rule was in use: look for point-to-point ringing
    if o.max_points <= 1 && o.method == Method::Trap {
        if let Some(r) = trap_ringing_at(&w) {
            w.diags.push(trap_ringing_diag(&r));
        }
    }
    Ok((w, thin.map(Thin::finish)))
}

/// Kept values per recorded point (the time included) from which a transient records on a second thread.
const REC_THREAD_MIN: usize = 64;
/// Values per block of points handed to the recording thread.
const REC_BLOCK: usize = 8192;

/// Where a transient's recorded points go: straight into the columns, or in blocks to the recording thread.
enum Sink<'a> {
    Here(&'a mut Waves),
    There(Feed<'a>),
}

/// The solver's end of the recording thread.
struct Feed<'a> {
    tx: Option<std::sync::mpsc::Sender<Vec<f64>>>,
    /// emptied blocks coming back (no allocation per block)
    free: std::sync::mpsc::Receiver<Vec<f64>>,
    buf: Vec<f64>,
    block: usize,
    /// blocks sent, and blocks the thread has put into the columns
    sent: usize,
    done: &'a std::sync::atomic::AtomicUsize,
    w: &'a std::sync::Mutex<Waves>,
    th: std::thread::ScopedJoinHandle<'a, ()>,
}

impl Feed<'_> {
    /// Hand the points gathered so far to the thread.
    fn send(&mut self) {
        if self.buf.is_empty() {
            return;
        }
        let next = self.free.try_recv().unwrap_or_else(|_| Vec::with_capacity(self.block));
        let b = std::mem::replace(&mut self.buf, next);
        if let Some(tx) = &self.tx {
            if tx.send(b).is_ok() {
                self.sent += 1;
            }
        }
    }
}

impl Sink<'_> {
    /// Answer a look at the run in progress with every point recorded so far.
    fn serve(&mut self, run: &run_state::Run) {
        match self {
            Sink::Here(w) => run.serve(w),
            Sink::There(f) => {
                if run.wanted() {
                    f.send();
                    while f.done.load(std::sync::atomic::Ordering::Acquire) < f.sent && !f.th.is_finished() {
                        std::thread::yield_now();
                    }
                    run.serve(&f.w.lock().unwrap_or_else(|e| e.into_inner()));
                }
            }
        }
    }
}

/// The peak-detect copy of every series that `tran_thin` keeps (see there).
struct Thin {
    w: Waves,
    width: f64,
    /// index of the slice being filled (t / width, rounded down)
    idx: i64,
    /// first and last time of the slice; per series (min, time of min, max, time of max)
    t0: f64,
    t1: f64,
    acc: Vec<(f64, f64, f64, f64)>,
    open: bool,
    ro_buf: Vec<(&'static str, f64)>,
}

impl Thin {
    fn new(like: &Waves, width: f64) -> Thin {
        let series = like.series.iter().map(|s| Series { name: s.name.clone(), unit: s.unit.clone(), values: vec![] }).collect::<Vec<_>>();
        let n = series.len();
        Thin { w: Waves { x_name: like.x_name.clone(), series, ..Waves::default() }, width, idx: 0, t0: 0.0, t1: 0.0, acc: vec![(0.0, 0.0, 0.0, 0.0); n], open: false, ro_buf: Vec::new() }
    }
    fn add(&mut self, e: &Engine, nn: usize, cur: &[(usize, usize, String)], pin_i: &[Vec<f64>], ro: &[(usize, usize, String, &'static str)]) {
        // the slice that holds t, by index (a long step can skip slices; a time on a boundary goes to one slice only)
        let idx = (e.t / self.width).floor() as i64;
        if self.open && idx > self.idx {
            self.flush();
        }
        if !self.open {
            self.idx = idx;
        }
        let (t, open) = (e.t, self.open);
        let acc = &mut self.acc;
        let mut put = |k: usize, v: f64| {
            let a = &mut acc[k];
            if !open {
                *a = (v, t, v, t);
                return;
            }
            if v < a.0 {
                a.0 = v;
                a.1 = t;
            }
            if v > a.2 {
                a.2 = v;
                a.3 = t;
            }
        };
        for n in 1..nn {
            put(n - 1, e.x[n]);
        }
        for (k, (pi, pin, _)) in cur.iter().enumerate() {
            put(nn - 1 + k, pin_i[*pi][*pin]);
        }
        let base = nn - 1 + cur.len();
        let mut last = usize::MAX;
        for (j, (pi, slot, _, _)) in ro.iter().enumerate() {
            if *pi != last {
                e.readouts_of(*pi, &mut self.ro_buf);
                last = *pi;
            }
            put(base + j, self.ro_buf.get(*slot).map_or(f64::NAN, |x| x.1));
        }
        if !open {
            self.t0 = t;
        }
        self.t1 = t;
        self.open = true;
    }
    fn flush(&mut self) {
        if !self.open {
            return;
        }
        let two = self.t1 > self.t0;
        self.w.t.push(self.t0);
        if two {
            self.w.t.push(self.t1);
        }
        for (s, &(lo, tlo, hi, thi)) in self.w.series.iter_mut().zip(&self.acc) {
            if two {
                let (a, b) = if tlo <= thi { (lo, hi) } else { (hi, lo) };
                s.values.push(a);
                s.values.push(b);
            } else {
                s.values.push(lo);
            }
        }
        self.open = false;
    }
    fn finish(mut self) -> Waves {
        self.flush();
        self.w
    }
}

/// Where a recorded transient shows point-to-point trapezoidal oscillation (see [`trap_ringing_at`]).
#[derive(Clone, Debug, PartialEq)]
pub struct TrapRing {
    /// The worst node, `V(SW)`.
    pub name: String,
    /// Length of its longest run of consecutive reversals.
    pub run: usize,
    /// Time of the first and of the last point of that run (s).
    pub t0: f64,
    pub t1: f64,
    /// Peak-to-peak size of the alternation inside the run (V).
    pub pp: f64,
}

impl TrapRing {
    /// The period of the alternation: two time points (s).
    pub fn period(&self) -> f64 {
        2.0 * (self.t1 - self.t0) / self.run.max(1) as f64
    }
}

/// Trapezoidal ringing in a recorded transient: a node voltage that reverses direction at every time point for 30
/// points or more, each step above 0.1 % of the node's range and 1 mV. Real signals and edges never reverse at
/// consecutive points; the trapezoidal rule leaves a stiff node's point-to-point oscillation undamped (a hard
/// switched MOSFET's switch node). Same test as `bs_models::accurate::trap_ringing` on ngspice waves. Returns the
/// worst node and its run length.
pub fn trap_ringing(w: &Waves) -> Option<(String, usize)> {
    trap_ringing_at(w).map(|r| (r.name, r.run))
}

/// [`trap_ringing`] with where and how big. What the test does and does not flag, measured (DF, 7 November,
/// `tests/df_ring.rs`): a lossless LC tank at 8, 20 and 50 points per period, series RLC steps at Q 2 to 200 at 20 and
/// 50 points per period, a transformer's leakage ring at 10 and 200 points per period, and a bare switch node ringing
/// at 12 ns with 1 ns steps are not flagged: a ring the steps resolve never reverses at consecutive points. The same
/// switch node with a 5 ns step (about two points per ring period) is flagged: a real ring the step cannot resolve
/// alternates from point to point and cannot be told from the numerical oscillation at that step, which is why the
/// message tells the reader to halve the step and to compare with the ring period of the stray L and C.
pub fn trap_ringing_at(w: &Waves) -> Option<TrapRing> {
    let mut best: Option<TrapRing> = None;
    // (node voltages: a part's readout in volts, `@B1[v]`, is no node)
    for s in w.series.iter().filter(|s| s.unit == "V" && !crate::readouts::is_signal(&s.name)) {
        let v = &s.values;
        if v.len() < 50 {
            continue;
        }
        let (lo, hi) = v.iter().filter(|x| x.is_finite()).fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), &x| (a.min(x), b.max(x)));
        if !(hi > lo) {
            continue;
        }
        let floor = ((hi - lo) * 1e-3).max(1e-3);
        let (mut run, mut longest, mut end) = (0usize, 0usize, 0usize);
        for k in 1..v.len() - 1 {
            let (d1, d2) = (v[k] - v[k - 1], v[k + 1] - v[k]);
            if d1 * d2 < 0.0 && d1.abs() > floor && d2.abs() > floor {
                run += 1;
                if run > longest {
                    longest = run;
                    end = k;
                }
            } else {
                run = 0;
            }
        }
        if longest >= 30 && best.as_ref().is_none_or(|b| longest > b.run) {
            let start = end + 1 - longest;
            let pp = v[start..=end].iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), &x| (a.min(x), b.max(x)));
            best = Some(TrapRing { name: s.name.clone(), run: longest, t0: w.t.get(start).copied().unwrap_or(0.0), t1: w.t.get(end).copied().unwrap_or(0.0), pp: pp.1 - pp.0 });
        }
    }
    best
}

/// The warning for a [`TrapRing`]: what it is, what it is not, how to tell and how to remove it.
pub fn trap_ringing_diag(r: &TrapRing) -> Diag {
    Diag::warning(
        "W_TRAP_RINGING",
        format!(
            "{} changes direction at each of {} time points in a row, {} to {}, {} peak to peak. The period is two time steps, {}. This is numerical oscillation from the trapezoidal rule, not the real circuit. It spoils the trace and peaks at that node, not the averages.",
            r.name,
            r.run,
            crate::diag::eng(r.t0, "s"),
            crate::diag::eng(r.t1, "s"),
            crate::diag::eng(r.pp, "V"),
            crate::diag::eng(r.period(), "s")
        ),
        "To remove it, set the integration method to Gear or Backward Euler in Setup (F6). To tell it from real ringing, run once with Gear: a numerical oscillation is gone, a real ring is still there.",
    )
}

/// AC with the circuit's `sim.ac` settings (source, fStart, fStop, ppd); missing
/// values: the first vsin / vdc / isin / idc source, 10 Hz, 10 MHz, 20 points per decade.
pub fn ac_default(c: &Circuit) -> Result<AcResult, Vec<Diag>> {
    let s = c.file.sim.ac.clone().unwrap_or_default();
    let source = match s.source.clone() {
        Some(x) => x,
        None => match c.parts.iter().find(|p| matches!(p.kind.as_str(), "vsin" | "vdc" | "isin" | "idc")) {
            Some(p) => p.id.clone(),
            None => {
                return Err(vec![Diag::error(
                    codes::E_PARAM,
                    "The circuit has no source to drive an AC analysis and sim.ac.source is not set.",
                    "Add a vsin source or set sim.ac.source to a source id.",
                )])
            }
        },
    };
    ac(c, &source, s.f_start.unwrap_or(10.0), s.f_stop.unwrap_or(1e7), s.ppd.unwrap_or(20))
}

/// Most frequency points one AC analysis may produce (memory guard).
pub const MAX_AC_POINTS: usize = 200_000;

/// Small-signal AC: `source` is the id of a vsin/vdc used as the 1 V AC source.
pub fn ac(c: &Circuit, source: &str, f_start: f64, f_stop: f64, pts_per_dec: u32) -> Result<AcResult, Vec<Diag>> {
    ac_with(c, source, f_start, f_stop, pts_per_dec, &SimOptions::default())
}

pub fn ac_with(c: &Circuit, source: &str, f_start: f64, f_stop: f64, pts_per_dec: u32, o: &SimOptions) -> Result<AcResult, Vec<Diag>> {
    let Some(si) = c.part_index(source) else {
        if source.trim().is_empty() {
            return Err(vec![Diag::error(codes::E_PARAM, "No AC source is chosen.", "Pick the input source in Setup (or set sim.ac.source to a source id).")]);
        }
        if let Some(why) = crate::circuit::bypass_reason(c, source) {
            return Err(vec![Diag::error(codes::E_PARAM, format!("AC source {why}, so it is not in the simulated circuit."), format!("Put {source} back in the circuit, or pick another source."))]);
        }
        return Err(vec![Diag::error(codes::E_PARAM, format!("AC source {source} is not in the circuit."), "Pick a voltage or current source id.")]);
    };
    let kind = c.parts[si].kind.as_str();
    if !matches!(kind, "vdc" | "vsin" | "vpulse" | "vpwl" | "vfunc" | "vsquare" | "idc" | "isin" | "ifunc" | "battery") {
        return Err(vec![Diag::error(
            codes::E_PARAM,
            format!("AC source {source} is a {kind}, not an independent source."),
            "Pick a vdc, vsin, idc or isin part as the AC source.",
        )
        .with_parts([source.to_string()])]);
    }
    if !(f_start > 0.0 && f_stop >= f_start && f_stop.is_finite()) {
        return Err(vec![Diag::error(
            codes::E_PARAM,
            format!("AC needs 0 < f_start <= f_stop with finite values (got {} to {}).", crate::diag::eng(f_start, "Hz"), crate::diag::eng(f_stop, "Hz")),
            "Set a positive, finite frequency range.",
        )]);
    }
    let want_pts = (f_stop / f_start).cr_log10() * pts_per_dec.max(1) as f64;
    if !(want_pts <= MAX_AC_POINTS as f64) {
        return Err(vec![Diag::error(
            codes::E_PARAM,
            format!("AC sweep from {} to {} at {pts_per_dec} points per decade has about {want_pts:.3e} points. The limit is {MAX_AC_POINTS}.", crate::diag::eng(f_start, "Hz"), crate::diag::eng(f_stop, "Hz")),
            "Narrow the frequency range or lower the points per decade.",
        )]);
    }
    let mut e = engine(c, o)?;
    e.op().map_err(|d| vec![d])?;
    let (g, cmat) = e.linearize().map_err(|d| vec![d])?;
    let n = e.n_unknowns();
    let mut lu: Lu<C64> = Lu::new(n, e.pattern());
    let ppd = pts_per_dec.max(1) as f64;
    let mut freqs = Vec::new();
    let dec = (f_stop / f_start).cr_log10();
    let npts = (dec * ppd).round() as usize + 1;
    for k in 0..npts {
        let f = if npts == 1 { f_start } else { f_start * 10f64.cr_powf(k as f64 / ppd) };
        freqs.push(f.min(f_stop));
    }
    let nn = c.nets.len();
    let mut out = AcResult { f: freqs.clone(), ..AcResult::default() };
    for net in 1..nn {
        out.series.push(AcSeries { name: format!("V({})", c.nets[net].name), mag_db: vec![], phase_deg: vec![] });
    }
    // diode / LED currents I(id): the node voltages alone do not give them (their small-signal conductance and
    // junction capacitance depend on the operating point), so keep each one's linearized row at its pin-0 node
    // (pin 1 with the sign flipped when pin 0 is ground): I = sum (G + jwC)[row][col] * x[col]
    let pos = e.pattern().pos.clone();
    let mut dev_rows: Vec<(usize, f64, Vec<(usize, f64, f64)>)> = vec![];
    for (i, p) in c.parts.iter().enumerate() {
        if !matches!(p.kind.as_str(), "diode" | "led") || p.nets.len() != 2 {
            continue;
        }
        let (row, sign) = if p.nets[0] != 0 { (p.nets[0], 1.0) } else { (p.nets[1], -1.0) };
        if row == 0 {
            continue;
        }
        let (gd, cd) = e.linearize_device(i);
        let ent: Vec<(usize, f64, f64)> = (1..pos.len()).filter(|&h| pos[h].0 == row && (gd[h] != 0.0 || cd[h] != 0.0)).map(|h| (pos[h].1, gd[h], cd[h])).collect();
        out.series.push(AcSeries { name: format!("I({})", p.id), mag_db: vec![], phase_deg: vec![] });
        dev_rows.push((out.series.len() - 1, sign, ent));
    }
    let br = e.devs[si].branch();
    // the swept source's small-signal drive: 1 (0 deg) unless the part sets `ac_mag` (and `ac_phase`, degrees), as SPICE `AC mag phase`
    let ac_drive = {
        let (m, ph) = (c.parts[si].num("ac_mag", 1.0), c.parts[si].num("ac_phase", 0.0));
        if m == 1.0 && ph == 0.0 {
            C64::new(1.0, 0.0)
        } else {
            C64::new(m * ph.to_radians().cr_cos(), m * ph.to_radians().cr_sin())
        }
    };
    let (pa, pb) = (c.parts[si].nets[0], c.parts[si].nets[1]);
    let mut vals = vec![C64::default(); g.len()];
    let mut rhs = vec![C64::default(); n + 1];
    for &f in &freqs {
        let w = 2.0 * std::f64::consts::PI * f;
        for k in 0..g.len() {
            vals[k] = C64::new(g[k], w * cmat[k]);
        }
        for d in &e.devs {
            d.ac_load(w, &mut vals);
        }
        vals[0] = C64::default();
        lu.factor(&vals).map_err(|_| {
            vec![Diag::error(codes::E_SINGULAR, format!("The AC equations are singular at {}.", crate::diag::eng(f, "Hz")), "Check for floating nets or loops of sources.")]
        })?;
        rhs.iter_mut().for_each(|v| *v = C64::default());
        match br {
            Some(b) => rhs[b] = ac_drive,
            None => {
                // current source: 1 A (or its `ac_mag`) leaving + into the circuit
                rhs[pa] += ac_drive;
                rhs[pb] -= ac_drive;
            }
        }
        rhs[0] = C64::default();
        lu.solve(&mut rhs);
        for net in 1..nn {
            let v = rhs[net];
            let s = &mut out.series[net - 1];
            s.mag_db.push((20.0 * v.norm().max(1e-300).cr_log10()).max(-300.0));
            s.phase_deg.push(v.arg().to_degrees());
        }
        for (si, sign, ent) in &dev_rows {
            let mut i = C64::default();
            for &(col, gv, cv) in ent {
                i += C64::new(gv, w * cv) * rhs[col];
            }
            i = i * C64::new(*sign, 0.0);
            let s = &mut out.series[*si];
            s.mag_db.push((20.0 * i.norm().max(1e-300).cr_log10()).max(-300.0));
            s.phase_deg.push(i.arg().to_degrees());
        }
    }
    out.diags = std::mem::take(&mut e.diags);
    Ok(out)
}

/// Solve at source value `to` starting from the solution at `from` (in `e.x`), halving the source
/// step where a warm solve fails (DC sweep continuation, at most 2^10 sub-steps).
fn dc_walk(e: &mut Engine, si: usize, from: f64, to: f64, depth: u32) -> Result<&'static str, Diag> {
    e.devs[si].set_dc(to);
    match e.op_from(true) {
        Ok(m) => Ok(m),
        Err(d) if depth >= 10 || d.code == codes::E_SINGULAR => Err(d),
        Err(_) => {
            let mid = 0.5 * (from + to);
            dc_walk(e, si, from, mid, depth + 1)?;
            dc_walk(e, si, mid, to, depth + 1)
        }
    }
}

/// Most points one DC sweep may have (each is an operating point).
pub const MAX_DC_POINTS: f64 = 1e6;

/// DC sweep of a source value (`v` of a voltage source, `i` of a current source).
pub fn dc_sweep(c: &Circuit, source: &str, start: f64, stop: f64, step: f64) -> Result<Waves, Vec<Diag>> {
    dc_sweep_with(c, source, start, stop, step, &SimOptions::default())
}

pub fn dc_sweep_with(c: &Circuit, source: &str, start: f64, stop: f64, step: f64, o: &SimOptions) -> Result<Waves, Vec<Diag>> {
    dc_sweep_keep(c, source, start, stop, step, o, None)
}

/// `dc_sweep_with` keeping only the series with `keep[k]` set (index as in `series_names`); the others are left out of
/// the result. A long sweep of a big circuit then holds just the signals asked for (the WASM `dcSweep` with names).
pub fn dc_sweep_keep(c: &Circuit, source: &str, start: f64, stop: f64, step: f64, o: &SimOptions, keep: Option<&[bool]>) -> Result<Waves, Vec<Diag>> {
    // the same convergence ladder as an operating point (`op_with`): a sweep point that plain Newton cannot solve (a
    // regulator coming out of its undervoltage lockout, whose finite-difference Jacobian steps across the 1 uA knee of its
    // output, D11) is not the end of the sweep; the whole sweep runs again with the first rung that solves it
    let secs = crate::doctor::stopwatch();
    let first = dc_sweep_once(c, source, start, stop, step, o, keep);
    let took = secs();
    let Err(errs) = first else { return first };
    if !o.rescue || !crate::doctor::is_convergence_failure(&errs) {
        return Err(errs);
    }
    let mut tried: Vec<String> = Vec::new();
    let budget = crate::doctor::Budget::new(took);
    // (a sweep walks from point to point: no start from rest)
    for r in crate::doctor::rungs(o, 0.0, false).into_iter().filter(|r| !r.opts.from_rest) {
        if budget.spent() {
            break;
        }
        match dc_sweep_once(c, source, start, stop, step, &r.opts, keep) {
            Ok(mut res) => {
                res.diags.insert(0, crate::doctor::success(c, &errs, &r, 0.0));
                return Ok(res);
            }
            Err(e) if crate::doctor::is_convergence_failure(&e) => tried.push(r.words.to_string()),
            Err(_) => break,
        }
    }
    let mut out = errs;
    if !tried.is_empty() {
        out.push(crate::doctor::failure(c, &out, &tried));
    }
    Err(out)
}

fn dc_sweep_once(c: &Circuit, source: &str, start: f64, stop: f64, step: f64, o: &SimOptions, keep: Option<&[bool]>) -> Result<Waves, Vec<Diag>> {
    let kept = |k: usize| keep.is_none_or(|m| m.get(k).copied().unwrap_or(false));
    let Some(si) = c.part_index(source) else {
        if source.trim().is_empty() {
            return Err(vec![Diag::error(codes::E_PARAM, "No sweep source is chosen.", "Pick the sweep source in Setup (or set sim.dc.source to a source id).")]);
        }
        if let Some(why) = crate::circuit::bypass_reason(c, source) {
            return Err(vec![Diag::error(codes::E_PARAM, format!("Sweep source {why}, so it is not in the simulated circuit."), format!("Put {source} back in the circuit, or pick another source."))]);
        }
        return Err(vec![Diag::error(codes::E_PARAM, format!("Sweep source {source} is not in the circuit."), "Pick a voltage or current source id.")]);
    };
    // each refusal says its own reason (a tiny step used to read "has no valid points")
    let refuse = |msg: String, fix: &str| Err(vec![Diag::error(codes::E_PARAM, msg, fix).with_parts([source.to_string()])]);
    if !(start.is_finite() && stop.is_finite() && step.is_finite()) {
        return refuse(format!("DC sweep of {source}: start {start}, stop {stop} and step {step} must be finite numbers."), "Enter finite numbers for start, stop and step.");
    }
    if step == 0.0 {
        return refuse(format!("DC sweep of {source}: the step is 0."), "Use a non-zero step.");
    }
    let count = (stop - start) / step;
    if count < 0.0 {
        return refuse(
            format!("DC sweep of {source} from {start} to {stop}: the step {step} points away from the stop value."),
            if step > 0.0 { "Use a negative step, or swap start and stop." } else { "Use a positive step, or swap start and stop." },
        );
    }
    if count > MAX_DC_POINTS {
        return refuse(
            format!(
                "DC sweep of {source} from {start} to {stop} with step {step} would need {:.3e} points. The limit is {MAX_DC_POINTS:.0e}.",
                count.floor() + 1.0
            ),
            &format!("Use a step of at least {} for this range.", crate::diag::eng((stop - start).abs() / MAX_DC_POINTS, "")),
        );
    }
    let mut e = engine(c, o)?;
    let cur = current_names(c);
    let nn = c.nets.len();
    let ro = crate::readouts::from_names(c, &e.readout_names());
    let ro_kept = kept_readouts(&ro, nn - 1 + cur.len(), kept);
    let mut ro_buf = Vec::new();
    let mut w = Waves { x_name: source.to_string(), ..Waves::default() };
    for n in 1..nn {
        w.series.push(Series { name: format!("V({})", c.nets[n].name), unit: "V".into(), values: vec![] });
    }
    for (_, _, name) in &cur {
        w.series.push(Series { name: name.clone(), unit: "A".into(), values: vec![] });
    }
    for (_, _, name, unit) in &ro {
        w.series.push(Series { name: name.clone(), unit: unit.to_string(), values: vec![] });
    }
    let npts = ((stop - start) / step + 1e-9).floor() as usize + 1;
    let mut pin_i = Vec::new();
    let run = run_state::begin();
    for k in 0..npts {
        if run.tick(k as f64 / npts as f64) {
            return Err(run_state::cancelled());
        }
        let v = start + step * k as f64;
        if !e.devs[si].set_dc(v) {
            return Err(vec![Diag::error(codes::E_PARAM, format!("{source} cannot be swept."), "Pick an independent source.").with_parts([source.to_string()])]);
        }
        // the first point is a full operating point: with op()'s gmin-shunt retry for an island the
        // LU calls singular (the shunt then stays for the rest of the sweep)
        let r = if k == 0 {
            // a cold operating point at an extreme first value (a -12 V supply on CMOS logic) can fail
            // where the unpowered circuit (source at 0) solves at once: walk from there
            e.op().or_else(|d| {
                if v == 0.0 || !e.devs[si].set_dc(0.0) || e.op().is_err() {
                    e.devs[si].set_dc(v);
                    return Err(d);
                }
                dc_walk(&mut e, si, 0.0, v, 0).map_err(|_| d)
            })
        } else {
            // continuation from the previous point; when that fails, approach this value in
            // smaller source steps from the last solved one
            let prev = start + step * (k - 1) as f64;
            e.op_from(true).or_else(|d| dc_walk(&mut e, si, prev, v, 1).map_err(|_| d))
        };
        r.map_err(|mut d| {
            d.message = format!("{} (sweep {} = {})", d.message.trim_end_matches('.'), source, v);
            vec![d]
        })?;
        w.t.push(v);
        for n in 1..nn {
            if kept(n - 1) {
                w.series[n - 1].values.push(e.x[n]);
            }
        }
        e.pin_currents_into(&mut pin_i);
        for (k2, (pi, pin, _)) in cur.iter().enumerate() {
            if kept(nn - 1 + k2) {
                w.series[nn - 1 + k2].values.push(pin_i[*pi][*pin]);
            }
        }
        for (pi, slots) in &ro_kept {
            e.readouts_of(*pi, &mut ro_buf);
            for (slot, k2) in slots {
                w.series[*k2].values.push(ro_buf.get(*slot).map_or(f64::NAN, |x| x.1));
            }
        }
    }
    w.diags = std::mem::take(&mut e.diags);
    if keep.is_some() {
        let mut k = 0;
        w.series.retain(|_| {
            k += 1;
            kept(k - 1)
        });
    }
    Ok(w)
}
