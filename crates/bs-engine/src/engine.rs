//! MNA core: unknowns, Newton-Raphson, DC operating point (gmin and source
//! stepping) and the adaptive transient (trapezoidal with backward-Euler
//! restarts, LTE control, breakpoints, event location, step halving).

use crate::circuit::Circuit;
use crate::device::{Device, DigitalValue};
use crate::diag::{codes, eng, Diag};
use crate::matrix::{Lu, Pattern, Singular};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Dc,
    Tran,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StKind {
    /// Charge (C), its derivative is a current.
    Charge,
    /// Flux (Wb), its derivative is a voltage.
    Flux,
}

/// Integration states: q[0] = present iterate, q[1] = t_n, q[2] = t_{n-1},
/// q[3] = t_{n-2}; c[0] = dq/dt now, c[1] = dq/dt at t_n.
#[derive(Clone, Debug, Default)]
pub struct States {
    pub q: [Vec<f64>; 4],
    pub c: [Vec<f64>; 2],
    pub kind: Vec<StKind>,
    pub owner: Vec<usize>,
}

impl States {
    #[inline]
    pub fn cq(&self, i: usize) -> f64 {
        self.c[0][i]
    }
    #[inline]
    pub fn q(&self, i: usize) -> f64 {
        self.q[0][i]
    }
    /// Charge at the last accepted time point.
    #[inline]
    pub fn q_prev(&self, i: usize) -> f64 {
        self.q[1][i]
    }
    fn alloc(&mut self, k: StKind, owner: usize) -> usize {
        for v in self.q.iter_mut() {
            v.push(0.0);
        }
        for v in self.c.iter_mut() {
            v.push(0.0);
        }
        self.kind.push(k);
        self.owner.push(owner);
        self.kind.len() - 1
    }
    /// Make the present values the whole history (after OP or edit).
    pub fn freeze(&mut self) {
        let q0 = self.q[0].clone();
        for k in 1..4 {
            self.q[k].copy_from_slice(&q0);
        }
        for v in self.c.iter_mut() {
            for x in v.iter_mut() {
                *x = 0.0;
            }
        }
    }
    fn rotate(&mut self) {
        self.q.rotate_right(1);
        let (a, b) = self.q.split_at_mut(1);
        a[0].copy_from_slice(&b[0]);
        self.c.swap(0, 1);
        let (a, b) = self.c.split_at_mut(1);
        a[0].copy_from_slice(&b[0]);
    }
}

#[derive(Clone, Debug)]
pub struct UnkInfo {
    /// The diagnostic name of an internal node or a branch current. Empty for a net unknown, whose name ("net OUT") is
    /// built by [`Engine::unk_name`] only when a diagnostic asks for it.
    pub name: String,
    pub is_current: bool,
    /// Owning part for internal unknowns.
    pub part: Option<usize>,
    /// The net of a node unknown, for its name; `None` for internal nodes and branch currents.
    pub net: Option<usize>,
}

/// Given to `Device::setup`.
pub struct Setup<'a> {
    pat: &'a mut Pattern,
    unk: &'a mut Vec<UnkInfo>,
    st: &'a mut States,
    part: usize,
    id: &'a str,
}

impl Setup<'_> {
    pub fn entry(&mut self, r: usize, c: usize) -> usize {
        self.pat.entry(r, c)
    }
    /// New internal node unknown.
    pub fn internal(&mut self, what: &str) -> usize {
        self.unk.push(UnkInfo { name: format!("{} internal node {}", self.id, what), is_current: false, part: Some(self.part), net: None });
        self.unk.len() - 1
    }
    /// New branch-current unknown.
    pub fn branch(&mut self, what: &str) -> usize {
        let name = if what.is_empty() { format!("the current of {}", self.id) } else { format!("the {} current of {}", what, self.id) };
        self.unk.push(UnkInfo { name, is_current: true, part: Some(self.part), net: None });
        self.unk.len() - 1
    }
    /// How many integration states exist so far (devices that need a zeroed copy of them).
    pub fn state_count(&self) -> usize {
        self.st.q[0].len()
    }
    pub fn state_charge(&mut self) -> usize {
        self.st.alloc(StKind::Charge, self.part)
    }
    pub fn state_flux(&mut self) -> usize {
        self.st.alloc(StKind::Flux, self.part)
    }
    pub fn part_index(&self) -> usize {
        self.part
    }
}

/// Given to `Device::load`.
pub struct LoadCtx<'a> {
    /// Present guess, indexed by unknown (0 = ground = 0 V).
    pub x: &'a [f64],
    /// Matrix values per handle (`cx.m[h] += g`): straight into the matrix, or logged on a worker (crate::par).
    pub m: crate::par::Stamps<'a>,
    pub rhs: crate::par::Stamps<'a>,
    /// The integration states this load may write (`integrate`) and read (`st.q_prev`).
    pub st: crate::par::StView<'a>,
    pub mode: Mode,
    /// Time of the point being solved.
    pub t: f64,
    /// Step (0 in DC).
    pub h: f64,
    /// Integration coefficient (2/h trap, 1/h BE, 0 DC).
    pub ag0: f64,
    pub trap: bool,
    /// Gear-2 (variable-step BDF2): the weights of the two previous charges, `[a1, a2]`, with `ag0` = a0
    /// (dq/dt = a0 q + a1 q[-1] + a2 q[-2]). `[0, 0]` unless the step uses Gear-2.
    pub gear: [f64; 2],
    /// Source stepping factor 0..1 (independent sources multiply by it).
    pub srcfact: f64,
    pub gmin: f64,
    /// Set by devices that limited a junction this iteration.
    pub noncon: bool,
    /// First iteration of a cold DC solve: junctions start near conduction.
    pub init: bool,
    /// First iteration of a transient time point: the guess is the accepted
    /// solution; devices limit against it (ngspice MODEINITPRED), not against
    /// the last iterate of a rejected attempt.
    pub pred: bool,
    /// Live/tran max step (for models that adapt detail, e.g. ripple).
    pub max_step: f64,
    /// Loading the initial state of `.tran ... uic`: parts with `ic` record it as their charge / flux
    /// (any other DC load records the state of the solution it sees).
    pub uic: bool,
    /// The patient solve of the convergence doctor (`Opts::patient`): finite-difference Jacobians (`FdLim`) take a finer
    /// perturbation. Off in every ordinary run, whose numbers stay exactly as they were.
    pub fine_fd: bool,
}

impl LoadCtx<'_> {
    /// Record charge/flux `q` of state `i`; returns (dq/dt, ag0).
    #[inline]
    pub fn integrate(&mut self, i: usize, q: f64) -> (f64, f64) {
        let i = i - self.st.off;
        self.st.q0[i] = q;
        if self.mode == Mode::Dc {
            self.st.c0[i] = 0.0;
            return (0.0, 0.0);
        }
        let mut cq = self.ag0 * (q - self.st.q1[i]);
        if self.gear[0] != 0.0 {
            // BDF2: a0 q + a1 q1 + a2 q2 (the weights sum to zero, so a constant charge has no current)
            cq = self.ag0 * q + self.gear[0] * self.st.q1[i] + self.gear[1] * self.st.q2[i];
        } else if self.trap {
            cq -= self.st.c1[i];
        }
        self.st.c0[i] = cq;
        (cq, self.ag0)
    }
    #[inline]
    pub fn v(&self, n: usize) -> f64 {
        self.x[n]
    }
    #[inline]
    pub fn dc(&self) -> bool {
        self.mode == Mode::Dc
    }
}

/// Given to `Device::event` / `Device::accept`.
pub struct AcceptCtx<'a> {
    pub x: &'a [f64],
    /// Solution at the previous accepted point.
    pub x_prev: &'a [f64],
    pub st: &'a States,
    pub t: f64,
    pub t_prev: f64,
    pub dc: bool,
    /// The start point of a `.tran ... uic` run ([`Engine::uic_start`]): every node at 0 V, no operating point was
    /// solved, so the currents there are not settled DC currents (a state that would settle to them starts at rest).
    pub uic: bool,
    /// Set by a device whose accepted change leaves the analog solution and its derivative continuous: a digital
    /// output that starts an [`Edge`](crate::device::Edge) ramp, or a scheduled change that only moves a delay queue.
    /// The engine clears it before every `accept`; `accept` returning `true` with it left clear is a discontinuity
    /// (a switch, a source step, a fuse blowing) and still restarts the integration as backward Euler. A smooth change
    /// keeps the order and the step history, so a digital buffer that switches every cycle does not damp a Pierce
    /// oscillator at coarse steps.
    pub smooth: &'a std::cell::Cell<bool>,
}

#[derive(Clone, Debug)]
pub struct Opts {
    pub reltol: f64,
    pub vntol: f64,
    pub abstol: f64,
    pub chgtol: f64,
    pub trtol: f64,
    pub gmin: f64,
    pub itl_dc: u32,
    pub itl_tran: u32,
    pub hmin: f64,
    /// The convergence doctor's slower DC solve: smaller increments in gmin, source and pseudo-transient stepping and many
    /// more of them. Off in every ordinary run, so those take the same steps as before.
    pub patient: bool,
    /// The convergence doctor's last start: the operating point from a short transient from rest (`op_in`).
    pub from_rest: bool,
    /// The doctor's last DC solve: gmin and source stepping go on after a singular matrix, as ngspice's do. A matrix can be singular at
    /// one iterate only: a node between two switches that are both off there, a feedback whose gain is just 1.
    pub past_singular: bool,
}

impl Default for Opts {
    fn default() -> Opts {
        Opts {
            reltol: 1e-3,
            vntol: 1e-6,
            abstol: 1e-12,
            chgtol: 1e-14,
            trtol: 7.0,
            gmin: 1e-12,
            itl_dc: 100,
            itl_tran: DEFAULT_ITL_TRAN,
            hmin: 1e-15,
            patient: false,
            from_rest: false,
            past_singular: false,
        }
    }
}


/// A value of the operating point that a further round left where it was, but for rounding.
fn unmoved(a: f64, b: f64) -> bool {
    a == b || a.is_nan() && b.is_nan() || (a - b).abs() <= 1e-9 + 1e-6 * a.abs().max(b.abs())
}

/// Saved states of a device, or of all of them, that differ by rounding only.
fn same_state(a: &[f64], b: &[f64]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| unmoved(*x, *y))
}

/// ngspice's ITL4 as this engine defaults it. Only this default is lifted while an update keeps walking one way (see
/// `newton`): a limit the user or a test asked for is kept as it is.
const DEFAULT_ITL_TRAN: u32 = 20;

/// Unknown count below which a failed DC solve is retried with the dense LU.
const SPARSE_DC_FALLBACK: usize = 40;

/// A Newton failure at a step this much shorter than the last step the truncation check rejected (but Newton solved) is the
/// check asking for more than the matrix can give (a gate edge into a transformer's leakage at reltol 1e-6 asked for 8e-15 s,
/// 1e-4 of the step, where C/h is 1e4 S beside conductances of 1e-7 S): that step is taken as it stands.
const LTE_NEWTON_GAP: f64 = 1e-3;
/// Newton iterations a predicted start may take before the step goes back to the exact start (Engine::predictor).
const PRED_MAXIT: u32 = 8;
/// Accepted steps without the predictor after its start failed.
const PRED_HOLD: u32 = 16;
/// Event location tolerance (s): steps that see an event are cut to this.
pub const EVENT_TOL: f64 = 1e-9;

pub struct PartRef {
    pub id: String,
    pub kind: String,
    /// Declared pin names (variant- and parameter-aware), for diagnostics. A type with a fixed pin list keeps the static
    /// table (no String per pin at `Engine::new`); a type whose pins depend on parameters keeps the built names.
    pub pin_names: PinNames,
    /// Behaves like a voltage constraint between its first two pins (source, inductor,
    /// 0-ohm link): used to name source loops in singular-matrix diagnostics.
    pub vlike: bool,
    pub nets: Vec<usize>,
    pub pins: Vec<[i32; 2]>,
    /// Carries an isolated ground domain's barrier (circuit.rs mark_iso_barriers).
    pub iso: bool,
}

/// Pin names of a part for diagnostics ([`PartRef::pin_names`]).
#[derive(Clone, Debug, PartialEq)]
pub enum PinNames {
    /// The declared table of a type whose pins are fixed (`res`: "1", "2"; `npn`: "c", "b", "e").
    Static(&'static [&'static str]),
    /// The names a parameter-dependent type builds (`conn` with a pinout, `subckt` with a pin list).
    Owned(Vec<String>),
}

impl PinNames {
    /// Pin `i`'s name; a pin past the declared names is numbered (`3`), as `params::pin_name` names it.
    pub fn name(&self, i: usize) -> std::borrow::Cow<'_, str> {
        match self {
            PinNames::Static(t) => t.get(i).copied().map_or_else(|| std::borrow::Cow::Owned((i + 1).to_string()), std::borrow::Cow::Borrowed),
            PinNames::Owned(v) => v.get(i).map_or_else(|| std::borrow::Cow::Owned((i + 1).to_string()), |s| std::borrow::Cow::Borrowed(s.as_str())),
        }
    }
}

pub enum NewtonFail {
    Singular(Singular),
    NoConv,
}

pub struct Engine {
    pub parts: Vec<PartRef>,
    pub net_names: Vec<String>,
    pub devs: Vec<Box<dyn Device>>,
    pub nnodes: usize,
    pub unk: Vec<UnkInfo>,
    pat: Pattern,
    lu: Lu<f64>,
    vals: Vec<f64>,
    rhs: Vec<f64>,
    /// Accepted solution.
    pub x: Vec<f64>,
    pub x_prev: Vec<f64>,
    xg: Vec<f64>,
    xold: Vec<f64>,
    /// Extra conductance from every node to ground once the DC point needed it (gmin-shunt).
    node_shunt: f64,
    /// scratch: residual for iterative refinement
    rref: Vec<f64>,
    /// How many times its tolerance the last Newton solve's round-off was (>= 1 only when the linear solve could not resolve the tolerance).
    solve_noise: f64,
    pub st: States,
    gmin_h: Vec<usize>,
    /// Diagonal handles of every node unknown (the circuit's nets and the internal nodes of an equivalent package):
    /// where the gmin-shunt fallback of [`Engine::op`] grounds a floating node (ngspice's rshunt reaches those too).
    shunt_h: Vec<usize>,
    /// pseudo-transient op: the stepping conductance pulls toward this solution instead of 0
    ptran_ref: Option<Vec<f64>>,
    /// Nets without any DC path to ground: always shunted with gmin.
    weak_h: Vec<usize>,
    pub opts: Opts,
    pub t: f64,
    /// Next step to try.
    pub h: f64,
    /// Last accepted step.
    pub h_last: f64,
    /// User max step.
    pub max_step: f64,
    dev_max_step: f64,
    order1: bool,
    /// ngspice CKTsaveDelta: the step that was cut to land on a breakpoint.
    save_delta: f64,
    /// ngspice CKTdelmin: smallest step (1e-11 * max step).
    delmin: f64,
    /// Accepted points since the last integration restart.
    npts: usize,
    pub(crate) times: [f64; 4],
    bp_devs: Vec<usize>,
    /// Devices with a dynamic step limit (`Device::step_limit`).
    limit_devs: Vec<usize>,
    pub iters: u32,
    pub total_iters: u64,
    pub steps: u64,
    pub rejected: u64,
    pub last_fail_devs: Vec<usize>,
    pub diags: Vec<Diag>,
    /// Console lines: (time, part id, text).
    pub logs: Vec<(f64, String, String)>,
    pub digital_names: Vec<(usize, String, u8)>,
    pub digital_log: Vec<(f64, usize, u64)>,
    dig_last: Vec<u64>,
    dig_buf: Vec<DigitalValue>,
    has_digital: Vec<usize>,
    all_linear: bool,
    /// the parts that own integration states, in part order (load_states_at_solution)
    st_devs: Vec<usize>,
    pub lte_dev: Option<usize>,
    /// Use backward Euler only (no trapezoidal).
    pub force_be: bool,
    /// Second-order Gear (BDF2) instead of the trapezoidal rule for the steps that are not backward-Euler restarts.
    pub gear2: bool,
    /// Gear-2 weights `[a0, a1, a2]` of the step being solved (all zero when it does not use Gear-2).
    gear_c: [f64; 3],
    /// Extra breakpoint (tran stop time).
    pub stop_bp: f64,
    /// Linear circuits: key of the matrix the LU currently holds.
    lu_key: Option<(bool, u64, u64)>,
    /// Trapezoidal ringing guard (on unless a caller turns it off): a charge or flux whose derivative zig-zags from one
    /// accepted trapezoidal step to the next (see `watch_ringing`) gets the next steps in Gear-2, which damps it.
    pub ring_guard: bool,
    /// Per state: consecutive accepted trapezoidal steps at which its derivative reversed direction.
    ring_run: Vec<u8>,
    /// Per state: the largest |dq/dt| of the run so far (the scale an alternation is measured against).
    ring_peak: Vec<f64>,
    /// Per state: dq/dt two accepted steps back.
    ring_prev: Vec<f64>,
    /// Per state: the size of its last zig-zag (0 when the last step had none).
    ring_amp: Vec<f64>,
    /// Gear-2 steps left in the window the guard opened.
    gear_left: u32,
    /// What the guard did in this run.
    pub ring: RingLog,
    /// Put the guard's note into `diags` when it first opens a window (the live view, which has no end of run).
    pub ring_note_once: bool,
    /// Parallel device load (big circuits, native builds): crate::par.
    par: crate::par::Par,
    /// Newton predictor (off by default; Simulate menu, `--predictor`): a transient step starts Newton from the
    /// accepted solution extrapolated along the last accepted step (ngspice MODEINITPRED) instead of from the accepted
    /// solution itself. Fewer iterations per step, results within tolerance but not bit-identical. A predicted start
    /// that does not converge is retried once from the exact start at the same step (`pred_fallbacks`).
    pub predictor: bool,
    /// Steps whose first Newton attempt started from the predicted point.
    pub pred_steps: u64,
    /// Steps where the predicted start did not converge and the exact start was used instead.
    pub pred_fallbacks: u64,
    /// The time of the first fallback.
    pred_first_fallback: Option<f64>,
    /// Accepted steps left before the predictor is used again after a fallback (an edge that defeated the
    /// extrapolation usually defeats the next few steps too, and each failed attempt costs its iterations).
    pred_hold: u32,
}

/// What the trapezoidal ringing guard did in a run (`Engine::ring`).
#[derive(Clone, Debug, Default)]
pub struct RingLog {
    /// Windows opened (each a few Gear-2 steps).
    pub windows: u64,
    /// Steps taken in Gear-2 because of the guard.
    pub gear_steps: u64,
    /// Time of the first and of the last window (s).
    pub first: f64,
    pub last: f64,
    /// Part whose charge or flux rang first.
    pub part: Option<usize>,
}

/// Consecutive accepted trapezoidal steps at which a derivative reverses direction that open a Gear-2 window. Two would
/// also catch a ring sampled at three points per period; a signal the steps resolve never reverses three times in a
/// row (under Gear-2 the ringing examples never reverse more than twice in a row).
const RING_RUN: u8 = 3;
/// Length of a Gear-2 window: BDF2 takes a stiff mode to nothing in about two steps.
const RING_GEAR_STEPS: u32 = 4;
/// Smallest alternation the guard acts on: of a charge's current (A) and of a flux's voltage (V). Below them the
/// alternation is solver noise that moves nothing.
const RING_FLOOR_I: f64 = 1e-6;
const RING_FLOOR_V: f64 = 1e-3;
/// ... and against the largest |dq/dt| the state had so far in the run.
const RING_REL: f64 = 1e-3;

/// Devices `reload_at_solution` loads again besides every part that owns integration states (which keeps the charge or flux
/// of the last Newton load otherwise: a JFET's drain capacitor started the transient 5 mV off the operating point, a diode's
/// diffusion charge 3.3 uV, a fan's rotor 8 mrad/s): the MOSFETs and JFETs, whose `limvds` / `fetlim` hold a step from 0 V
/// to the converged solution without the iteration noticing, and the capacitors and inductors. Every other device either
/// keeps no state from the load or limits through `noncon`.
fn reload_kind(kind: &str) -> bool {
    matches!(kind, "nmos" | "pmos" | "njf" | "pjf" | "cap" | "ind")
}

impl Engine {
    pub fn new(c: &Circuit) -> Result<Engine, Vec<Diag>> {
        let mut devs: Vec<Box<dyn Device>> = Vec::with_capacity(c.parts.len());
        let mut diags = Vec::new();
        for p in &c.parts {
            let linked = crate::devices::ext::sensors::with_link(c, p);
            let p = linked.as_ref().unwrap_or(p);
            match crate::devices::build(p) {
                Ok(d) => devs.push(d),
                Err(d) => diags.push(d),
            }
        }
        if !diags.is_empty() {
            return Err(diags);
        }
        let nnodes = c.nets.len();
        let mut unk: Vec<UnkInfo> = c
            .nets
            .iter()
            .enumerate()
            .map(|(i, _)| UnkInfo { name: String::new(), is_current: false, part: None, net: Some(i) })
            .collect();
        let mut pat = Pattern::new();
        let mut st = States::default();
        for (i, d) in devs.iter_mut().enumerate() {
            let mut s = Setup { pat: &mut pat, unk: &mut unk, st: &mut st, part: i, id: &c.parts[i].id };
            d.setup(&mut s);
        }
        let mut gmin_h = Vec::new();
        for k in 1..nnodes {
            gmin_h.push(pat.entry(k, k));
        }
        // the gmin-shunt fallback of `op()`: every node unknown, the circuit's nets and the internal nodes of a
        // translated network package alike (a floating internal node is not among the circuit's nets)
        let shunt_h: Vec<usize> = (1..unk.len()).filter(|&k| !unk[k].is_current).map(|k| pat.entry(k, k)).collect();
        let weak_h: Vec<usize> = weak_nets(c).into_iter().map(|k| pat.entry(k, k)).collect();
        // every unknown needs a diagonal entry for the pattern (pivoting may still pick off-diagonals)
        let n = unk.len() - 1;
        let lu = Lu::new(n, &pat);
        let vals = vec![0.0; pat.len()];
        let bp_devs = (0..devs.len()).filter(|&i| devs[i].has_breakpoints()).collect();
        let limit_devs = (0..devs.len()).filter(|&i| devs[i].has_step_limit()).collect();
        let dev_max_step = devs.iter().map(|d| d.max_step()).fold(f64::INFINITY, f64::min);
        let mut has_digital = Vec::new();
        let mut digital_names = Vec::new();
        let mut buf = Vec::new();
        for (i, d) in devs.iter().enumerate() {
            buf.clear();
            d.digital(&mut buf);
            if !buf.is_empty() {
                has_digital.push(i);
                for v in &buf {
                    digital_names.push((i, format!("{}.{}", c.parts[i].id, v.name), v.width));
                }
            }
        }
        let nu = unk.len();
        let all_linear = c.parts.iter().all(crate::devices::part_is_linear);
        let mut st_devs = st.owner.clone();
        st_devs.sort_unstable();
        st_devs.dedup();
        Ok(Engine {
            parts: c.parts.iter().map(part_ref).collect(),
            net_names: c.nets.iter().map(|n| n.name.clone()).collect(),
            devs,
            nnodes,
            unk,
            pat,
            lu,
            vals,
            rhs: vec![0.0; nu],
            x: vec![0.0; nu],
            x_prev: vec![0.0; nu],
            xg: vec![0.0; nu],
            xold: vec![0.0; nu],
            rref: Vec::with_capacity(nu),
            solve_noise: 1.0,
            node_shunt: 0.0,
            st,
            gmin_h,
            shunt_h,
            ptran_ref: None,
            weak_h,
            opts: Opts::default(),
            t: 0.0,
            h: 0.0,
            h_last: 0.0,
            max_step: f64::INFINITY,
            dev_max_step,
            order1: true,
            save_delta: f64::INFINITY,
            delmin: 1e-15,
            npts: 0,
            times: [0.0; 4],
            bp_devs,
            limit_devs,
            iters: 0,
            total_iters: 0,
            steps: 0,
            rejected: 0,
            last_fail_devs: Vec::new(),
            diags: Vec::new(),
            logs: Vec::new(),
            digital_names,
            digital_log: Vec::new(),
            dig_last: Vec::new(),
            dig_buf: Vec::new(),
            has_digital,
            all_linear,
            st_devs,
            lte_dev: None,
            force_be: false,
            gear2: false,
            gear_c: [0.0; 3],
            stop_bp: f64::INFINITY,
            lu_key: None,
            ring_guard: true,
            ring_run: Vec::new(),
            ring_peak: Vec::new(),
            ring_prev: Vec::new(),
            ring_amp: Vec::new(),
            gear_left: 0,
            ring: RingLog::default(),
            ring_note_once: false,
            par: crate::par::Par::default(),
            predictor: false,
            pred_steps: 0,
            pred_fallbacks: 0,
            pred_first_fallback: None,
            pred_hold: 0,
        })
    }

    /// Re-read pin positions, pin names and the voltage-like flag of every part from `c`
    /// (same parts on the same nets, e.g. after a move or a parameter edit), so diagnostics
    /// highlight where the parts are now.
    pub fn refresh_part_refs(&mut self, c: &Circuit) {
        if c.parts.len() == self.parts.len() {
            self.parts = c.parts.iter().map(part_ref).collect();
        }
    }

    /// Part `i`'s stored charges and fluxes that are not proportional to one value (`Device::charges`), read before an
    /// in-place update and handed to `keep_on_update`.
    pub fn charges_of(&self, i: usize) -> Vec<(usize, f64)> {
        self.devs[i].charges(&self.x)
    }

    /// Part `i` changed from `old` to `new` in place while running: its stored charges and fluxes move with the new
    /// value (`Device::keep_on_update`, `Device::charges` against `pre`), so a capacitor keeps its voltage and an inductor
    /// its current. The history (all saved points and their rates) moves together, so the next step sees a consistent past.
    pub fn keep_on_update(&mut self, i: usize, old: &crate::circuit::Part, new: &crate::circuit::Part, pre: Vec<(usize, f64)>) {
        if !pre.is_empty() {
            let post = self.devs[i].charges(&self.x);
            for (&(k, a), (k2, b)) in pre.iter().zip(post) {
                let d = b - a;
                if k == k2 && d.is_finite() && d != 0.0 && k < self.st.kind.len() {
                    self.st.q.iter_mut().for_each(|q| q[k] += d);
                }
            }
        }
        let t = self.t;
        self.devs[i].keep_phase(old, new, t);
        for k in self.devs[i].keep_on_update(old, new, &self.x) {
            match k {
                crate::device::Keep::Scale(k, r) if r.is_finite() && k < self.st.kind.len() => {
                    self.st.q.iter_mut().for_each(|q| q[k] *= r);
                    self.st.c.iter_mut().for_each(|c| c[k] *= r);
                }
                crate::device::Keep::Shift(k, d) if d.is_finite() && k < self.st.kind.len() => {
                    self.st.q.iter_mut().for_each(|q| q[k] += d);
                }
                _ => {}
            }
        }
    }

    /// One part's parameters changed in place (`Live::set_param`).
    pub fn refresh_part_ref(&mut self, i: usize, p: &crate::circuit::Part) {
        if let Some(r) = self.parts.get_mut(i) {
            *r = part_ref(p);
        }
    }

    pub fn n_unknowns(&self) -> usize {
        self.unk.len() - 1
    }

    /// The name of unknown `i` for a diagnostic: "net OUT", "Q1 internal node rc", "the current of V1". A net unknown's
    /// name is built here from the net name, not at `Engine::new` (a large deck has one per net and most runs never
    /// print a diagnostic).
    pub fn unk_name(&self, i: usize) -> std::borrow::Cow<'_, str> {
        let u = &self.unk[i];
        match (&u.name, u.net) {
            (name, _) if !name.is_empty() => std::borrow::Cow::Borrowed(name),
            (_, Some(net)) => std::borrow::Cow::Owned(format!("net {}", self.net_names[net])),
            _ => std::borrow::Cow::Borrowed(""),
        }
    }

    /// Every device's `load` at `self.xg` into `vals` / `rhs` (zeroed by the caller). Big circuits load on several
    /// threads (crate::par) with the same bits as this serial loop. Returns `noncon`.
    fn load_all(&mut self, args: crate::par::LoadArgs) -> bool {
        if let crate::par::Par::On(p) = &mut self.par {
            return p.load(&mut self.devs, &self.xg, &mut self.st, args, &mut self.vals, &mut self.rhs);
        }
        let probe = !matches!(self.par, crate::par::Par::Off) && {
            let owner_ok = self.st.owner.windows(2).all(|w| w[0] <= w[1]);
            self.par.wants_probe(self.devs.len(), owner_ok)
        };
        let mut cx = args.ctx(&self.xg, crate::par::Stamps::direct(&mut self.vals), crate::par::Stamps::direct(&mut self.rhs), crate::par::StView::of(&mut self.st));
        if probe {
            let mut times = Vec::with_capacity(self.devs.len());
            for d in self.devs.iter_mut() {
                let t0 = std::time::Instant::now();
                d.load(&mut cx);
                times.push(t0.elapsed().as_nanos() as u64);
            }
            let noncon = cx.noncon;
            self.par.probe(&times, &self.st.owner);
            return noncon;
        }
        for d in self.devs.iter_mut() {
            d.load(&mut cx);
        }
        cx.noncon
    }

    /// Threads the device load of this engine uses (1 = serial).
    pub fn load_threads(&self) -> usize {
        match &self.par {
            crate::par::Par::On(p) => p.chunks(),
            _ => 1,
        }
    }

    /// One Newton solve at the present settings. Starts from `self.xg`.
    #[allow(clippy::too_many_arguments)]
    fn newton(&mut self, mode: Mode, t: f64, h: f64, trap: bool, srcfact: f64, diag: f64, maxit: u32, init: bool) -> Result<u32, NewtonFail> {
        let gear_c = if mode == Mode::Tran { self.gear_c } else { [0.0; 3] };
        let ag0 = match mode {
            Mode::Dc => 0.0,
            Mode::Tran => {
                if gear_c[0] != 0.0 {
                    gear_c[0]
                } else if trap {
                    2.0 / h
                } else {
                    1.0 / h
                }
            }
        };
        let nu = self.unk.len();
        crate::num::set_conv_tol(self.opts.reltol, self.opts.abstol);
        // A transient solve at the default limit is allowed more iterations while it is still walking one way (see `rev`
        // below), up to 5 times as many. A limit that was set (Setup, ITL4, a test that forces a failure) is kept.
        let mut limit = maxit;
        let hard = if mode == Mode::Tran && maxit == DEFAULT_ITL_TRAN { maxit.saturating_mul(5) } else { maxit };
        for it in 0..hard {
            if it >= limit {
                break;
            }
            // a DC solve inside a convergence ladder whose iteration budget is used up fails at once (doctor::Budget)
            if mode == Mode::Dc && !crate::doctor::dc_work_tick() {
                return Err(NewtonFail::NoConv);
            }
            self.vals.iter_mut().for_each(|v| *v = 0.0);
            self.rhs.iter_mut().for_each(|v| *v = 0.0);
            let args = crate::par::LoadArgs {
                mode,
                t,
                h,
                ag0,
                trap,
                gear: [gear_c[1], gear_c[2]],
                srcfact,
                gmin: self.opts.gmin,
                fine_fd: self.opts.patient,
                init: init && it == 0,
                pred: mode == Mode::Tran && it == 0,
                max_step: self.max_step,
                uic: false,
            };
            let noncon = self.load_all(args);
            if diag != 0.0 {
                for &hh in &self.gmin_h {
                    self.vals[hh] += diag;
                }
                if let Some(r) = &self.ptran_ref {
                    for k in 1..=self.gmin_h.len() {
                        self.rhs[k] += diag * r[k];
                    }
                }
            }
            for &hh in &self.weak_h {
                self.vals[hh] += self.opts.gmin;
            }
            if self.node_shunt > 0.0 {
                for &hh in &self.shunt_h {
                    self.vals[hh] += self.node_shunt;
                }
            }
            self.vals[0] = 0.0;
            self.rhs[0] = 0.0;
            let key = (mode == Mode::Dc, ag0.to_bits(), diag.to_bits());
            if !(self.all_linear && self.lu_key == Some(key)) {
                self.lu_key = None;
                if let Err(s) = self.lu.factor(&self.vals) {
                    return Err(NewtonFail::Singular(s));
                }
                if self.all_linear {
                    self.lu_key = Some(key);
                }
            }
            // (also from the third iteration on: round-off then limits convergence)
            // tiny steps make capacitor conductances (C/h) dwarf the rest: one step of
            // iterative refinement keeps ideal-source rows exact (no LU round-off noise in
            // the charges, which the truncation-error estimate would read as curvature)
            let refine = mode == Mode::Tran && (it >= 2 || self.max_step.is_finite() && ag0 * self.max_step > 1e4);
            if refine {
                self.rref.clear();
                self.rref.extend_from_slice(&self.rhs);
            }
            self.lu.solve(&mut self.rhs);
            if refine {
                for (k, &(r, c)) in self.pat.pos.iter().enumerate().skip(1) {
                    self.rref[r] -= self.vals[k] * self.rhs[c];
                }
                self.rref[0] = 0.0;
                self.lu.solve(&mut self.rref);
                let mut nz = 1.0f64;
                for k in 1..nu {
                    self.rhs[k] += self.rref[k];
                    let tk = self.opts.reltol * self.rhs[k].abs() + if self.unk[k].is_current { self.opts.abstol } else { self.opts.vntol };
                    nz = nz.max(self.rref[k].abs() / tk);
                }
                self.solve_noise = nz.min(1e3);
            } else {
                self.solve_noise = 1.0;
            }
            self.iters = it + 1;
            self.total_iters += 1;
            // rhs now holds the new solution
            // ngspice niiter.c returns only in MODEINITFLOAT: after the MODEINITJCT load (`init`) comes one MODEINITFIX
            // iteration that may switch to FLOAT but never ends the solve. A MOSFET whose terminals are all held by sources
            // had its gate limited (fetlim, no noncon) into cut-off by the second load, where gm = 0 passes its current
            // test, and the solve ended there with the drain current of the cut-off channel (RV2-6)
            let mut conv = !noncon && (it > u32::from(init) || self.all_linear);
            let mut finite = true;
            // round-off floor of the branch currents: they come out of KCL rows whose terms
            // (C/h * v at tiny steps) can be many orders larger than the current itself
            // round-off floor of the branch currents (computed only when a current misses its
            // tolerance): they come out of KCL rows whose terms (C/h * v at tiny steps) can be
            // many orders larger than the current itself
            let mut cur_floor = -1.0f64;
            for k in 1..nu {
                let xn = self.rhs[k];
                if !xn.is_finite() {
                    finite = false;
                    conv = false;
                    break;
                }
                if conv {
                    let xo = self.xg[k];
                    let cur = self.unk[k].is_current;
                    // From the fourth iteration on, the correction of the refinement step is the round-off of the linear solve
                    // itself. A node that floats on a conductance of 1e-7 S beside capacitors of 1e4 S (a tiny step behind a
                    // switching edge: C/h) is known no better than that however often Newton iterates, and the 2-cycle it
                    // makes between two roundings of the same answer never met the tolerance (E_TIMESTEP / E_SINGULAR in
                    // hard-switched supplies with leakage at reltol 1e-6)
                    let noise = if refine && it >= 3 { 4.0 * self.rref[k].abs() } else { 0.0 };
                    let tol = self.opts.reltol * xn.abs().max(xo.abs()) + if cur { self.opts.abstol } else { self.opts.vntol } + noise;
                    let d = (xn - xo).abs();
                    if d > tol {
                        if cur && mode == Mode::Tran {
                            if cur_floor < 0.0 {
                                cur_floor = self.kcl_floor(nu);
                            }
                            if d > cur_floor {
                                conv = false;
                            }
                        } else {
                            conv = false;
                        }
                    }
                }
            }
            // a transient Newton solve that has not converged after 8 iterations is usually caught in
            // a 2-cycle between two junction linearisations (bridge diodes at the 1e-17 s steps after a
            // gate-edge breakpoint): from then on take half of each update, which breaks the cycle.
            // Only while the update reverses direction: a junction still walking up under pnjlim (an
            // LED from 0 V to its 1.9 V knee after a logic output steps to 5 V) moves one way every
            // iteration, and halving its updates left it short of tolerance at iteration 20 at any h
            let reversing = || (1..nu).map(|k| (self.rhs[k] - self.xg[k]) * (self.xg[k] - self.xold[k])).sum::<f64>() < 0.0;
            let rev = mode == Mode::Tran && !conv && finite && (it >= 8 || it + 1 >= limit) && reversing();
            if mode == Mode::Tran && it >= 8 && !conv && finite && rev {
                for k in 1..nu {
                    self.rhs[k] = 0.5 * (self.rhs[k] + self.xg[k]);
                }
            }
            // The limit that would end the solve is lifted one iteration at a time while the update still goes the same
            // way as the last one. Two saturated transistors cut off at once (water-level-alarm-darlington: the base
            // current of 1.8 mA goes to nothing) come down their junctions' exponential about one thermal voltage per
            // iteration and are 25 to 40 iterations from the answer; with the 20 allowed the step was divided by 8 until
            // 2.5e-16 s, where C/h of the buzzer's motional capacitor (2e11 S) leaves the matrix at round-off
            // (E_SINGULAR, E_TIMESTEP), a failure ngspice does not have. A solve that reverses is stopped as before.
            if mode == Mode::Tran && !conv && finite && it + 1 >= limit && limit < hard && !rev {
                limit += 1;
            }
            std::mem::swap(&mut self.xold, &mut self.xg);
            self.xg.copy_from_slice(&self.rhs);
            self.xg[0] = 0.0;
            if !finite {
                // restart from the old guess, cannot recover in this solve
                self.xg.copy_from_slice(&self.xold);
                return Err(NewtonFail::NoConv);
            }
            if self.all_linear && !noncon {
                // a linear system is solved exactly by one solve; reload once
                // at the solution so the integration states hold its charges
                self.vals.iter_mut().for_each(|v| *v = 0.0);
                self.rhs.iter_mut().for_each(|v| *v = 0.0);
                let mut cx = LoadCtx {
                    x: &self.xg,
                    m: crate::par::Stamps::direct(&mut self.vals),
                    rhs: crate::par::Stamps::direct(&mut self.rhs),
                    st: crate::par::StView::of(&mut self.st),
                    mode,
                    t,
                    h,
                    ag0,
                    trap,
                gear: [gear_c[1], gear_c[2]],
                    srcfact,
                    gmin: self.opts.gmin,
                    fine_fd: self.opts.patient,
                    noncon: false,
                    init: false,
            pred: false,
            uic: false,
                    max_step: self.max_step,
                };
                for d in self.devs.iter_mut() {
                    d.load(&mut cx);
                }
                return Ok(it + 1);
            }
            if conv {
                let mut ok = self.devs.iter().all(|d| d.converged(&self.xg));
                if !ok && mode == Mode::Tran && it >= 2 {
                    // device current tests share the round-off floor of the KCL rows
                    if cur_floor < 0.0 {
                        cur_floor = self.kcl_floor_at(nu, true);
                    }
                    if cur_floor > self.opts.abstol {
                        crate::num::set_conv_tol(self.opts.reltol, cur_floor);
                        ok = self.devs.iter().all(|d| d.converged(&self.xg));
                        crate::num::set_conv_tol(self.opts.reltol, self.opts.abstol);
                    }
                }
                if ok {
                    if mode == Mode::Tran {
                        self.load_states_at_solution(args);
                    }
                    return Ok(it + 1);
                }
            }
        }
        Err(NewtonFail::NoConv)
    }

    /// Load the parts that keep integration states once more at the converged solution (in `xg`), so the charges and
    /// fluxes the step keeps (and its truncation check reads) are the solution's. The last Newton load was at the iterate
    /// before it, up to reltol of each node away (the ngspice way). A current step into C parallel to a diode, against
    /// its closed form: at 1 us steps 4.3e-6 V off with the states of the last load (ngspice 4.3e-6 V too), 5.6e-7 V with
    /// them at the solution; at 0.1 us 4.4e-8 V and 4.8e-9 V (tests/states_at_solution.rs). Only the parts that own states
    /// are loaded (serial); the matrix and right-hand side it leaves are not used (the next solve starts from zero).
    fn load_states_at_solution(&mut self, args: crate::par::LoadArgs) {
        let args = crate::par::LoadArgs { init: false, pred: false, ..args };
        self.vals.iter_mut().for_each(|v| *v = 0.0);
        self.rhs.iter_mut().for_each(|v| *v = 0.0);
        if let crate::par::Par::On(_) = &self.par {
            self.load_all(args);
            return;
        }
        let mut cx = args.ctx(&self.xg, crate::par::Stamps::direct(&mut self.vals), crate::par::Stamps::direct(&mut self.rhs), crate::par::StView::of(&mut self.st));
        for &k in &self.st_devs {
            self.devs[k].load(&mut cx);
        }
    }

    /// 64 eps * the largest |A_rj x_j| row sum at the new solution (still in `rhs`).
    fn kcl_floor(&mut self, nu: usize) -> f64 {
        self.kcl_floor_at(nu, false)
    }

    /// Same; `in_xg`: the solution was already moved to `xg`.
    fn kcl_floor_at(&mut self, nu: usize, in_xg: bool) -> f64 {
        self.rref.clear();
        self.rref.resize(nu, 0.0);
        let x = if in_xg { &self.xg } else { &self.rhs };
        for (k, &(r, c)) in self.pat.pos.iter().enumerate().skip(1) {
            self.rref[r] += (self.vals[k] * x[c]).abs();
        }
        64.0 * f64::EPSILON * self.rref[1..].iter().cloned().fold(0.0, f64::max)
    }

    /// Devices sorted by their largest update in the last Newton iteration.
    fn worst_devices(&self) -> Vec<usize> {
        let mut score: Vec<(f64, usize)> = Vec::new();
        for (i, p) in self.parts.iter().enumerate() {
            if p.kind == "gnd" {
                continue;
            }
            let mut m = 0.0f64;
            for &n in &p.nets {
                if n != 0 {
                    m = m.max((self.xg[n] - self.xold[n]).abs());
                }
            }
            for (k, u) in self.unk.iter().enumerate() {
                if u.part == Some(i) && !u.is_current {
                    m = m.max((self.xg[k] - self.xold[k]).abs());
                }
            }
            if m.is_nan() {
                m = f64::INFINITY;
            }
            score.push((m, i));
        }
        // nonlinear devices cause Newton trouble; linear and no-physics parts only follow
        let follows = |k: &str| crate::devices::is_linear(k) || crate::devices::is_passthrough(k);
        if score.iter().any(|s| s.0 > 0.0 && !follows(&self.parts[s.1].kind)) {
            score.retain(|s| !follows(&self.parts[s.1].kind));
        }
        score.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        score.into_iter().take(3).filter(|s| s.0 > 0.0).map(|s| s.1).collect()
    }

    fn describe_dev(&self, i: usize, x: &[f64]) -> String {
        let p = &self.parts[i];
        let mut s = Vec::new();
        for (k, &n) in p.nets.iter().enumerate() {
            let pin = p.pin_names.name(k);
            s.push(format!("{} {} on {}", pin, eng(x[n], "V"), self.net_names[n]));
        }
        format!("{} ({})", p.id, s.join(", "))
    }

    fn singular_diag(&self, s: Singular, t: Option<f64>) -> Diag {
        let u = &self.unk[s.col.min(self.unk.len() - 1)];
        let mut d = if s.col < self.nnodes {            let net = s.col;
            let pins: Vec<String> = self
                .parts
                .iter()
                .flat_map(|p| p.nets.iter().enumerate().filter(move |(_, &n)| n == net).map(move |(k, _)| format!("{} pin {}", p.id, p.pin_names.name(k))))
                .take(4)
                .collect();
            Diag::error(
                codes::E_SINGULAR,
                format!("The circuit equations are singular at net {} ({}): its voltage is not determined.", self.net_names[net], pins.join(", ")),
                if self.parts.iter().any(|p| p.iso) {
                    format!(
                        "Connect net {} to ground through a resistor or a source. On an isolated ground, raise c_iso or lower r_iso.",
                        self.net_names[net]
                    )
                } else {
                    format!("Connect net {} to ground through a resistor or a source.", self.net_names[net])
                },
            )
            .with_parts(self.parts.iter().filter(|p| p.nets.contains(&net)).map(|p| p.id.clone()))
        } else if let Some(lp) = u.part.filter(|_| u.is_current).and_then(|p| self.source_loop(p)) {
            // the branch closes a loop of sources / inductors / 0-ohm links
            let ids: Vec<String> = lp.iter().map(|&i| self.parts[i].id.clone()).collect();
            Diag::error(
                codes::E_VSRC_LOOP,
                format!(
                    "{} form a loop of voltage sources, inductors and 0 Ω links. The current of {} is not determined.",
                    crate::checks::join_and(&ids),
                    ids[0]
                ),
                format!("Remove one of {} or put a resistor in the loop.", crate::checks::join_and(&ids)),
            )
            .with_parts(ids.clone())
            .with_at(lp.iter().filter_map(|&i| self.parts[i].pins.first().copied()))
        } else {
            let pid = u.part.map(|p| self.parts[p].id.clone()).unwrap_or_default();
            Diag::error(
                codes::E_SINGULAR,
                format!("The circuit equations are singular at {}: it is not determined.", self.unk_name(s.col.min(self.unk.len() - 1))),
                if u.is_current {
                    format!("Check that {} is not in a loop of sources or inductors, or across an open.", pid)
                } else {
                    format!("Check the connections of {}.", pid)
                },
            )
            .with_parts([pid])
        };
        if let Some(t) = t {
            d = d.at_time(t);
        }
        d
    }

    /// Parts forming a loop with voltage-like part `p` (p first), if any: a path between its
    /// two nets made only of other voltage-like parts.
    fn source_loop(&self, p: usize) -> Option<Vec<usize>> {
        let pr = &self.parts[p];
        if !pr.vlike || pr.nets.len() < 2 {
            return None;
        }
        let (a, b) = (pr.nets[0], pr.nets[1]);
        let mut prev: std::collections::HashMap<usize, (usize, usize)> = std::collections::HashMap::new();
        let mut q = std::collections::VecDeque::from([a]);
        prev.insert(a, (usize::MAX, usize::MAX));
        while let Some(n) = q.pop_front() {
            if n == b {
                let mut out = vec![p];
                let mut k = b;
                while let Some(&(pn, part)) = prev.get(&k) {
                    if part == usize::MAX {
                        break;
                    }
                    out.push(part);
                    k = pn;
                }
                return Some(out);
            }
            for (i, o) in self.parts.iter().enumerate() {
                if i == p || !o.vlike || o.nets.len() < 2 {
                    continue;
                }
                let (x, y) = (o.nets[0], o.nets[1]);
                let other = if x == n { y } else if y == n { x } else { continue };
                if let std::collections::hash_map::Entry::Vacant(e) = prev.entry(other) {
                    e.insert((n, i));
                    q.push_back(other);
                }
            }
        }
        None
    }

    fn newton_diag(&self, t: Option<f64>, h: Option<f64>) -> Diag {
        let worst = self.worst_devices();
        let names: Vec<String> = worst.iter().map(|&i| self.parts[i].id.clone()).collect();
        let desc: Vec<String> = worst.iter().take(2).map(|&i| self.describe_dev(i, &self.xg)).collect();
        let when = match (t, h) {
            (Some(t), Some(h)) => format!(" at t = {} (step {})", eng(t, "s"), eng(h, "s")),
            (Some(t), None) => format!(" at t = {}", eng(t, "s")),
            _ => " for the DC operating point".to_string(),
        };
        let msg = if desc.is_empty() {
            format!("Newton iteration did not converge{when}.")
        } else {
            format!("Newton iteration did not converge{when}. Largest update in {}.", desc.join("; "))
        };
        let fix = if let Some(n) = names.first() {
            format!("Check the values and connections of {n}, or add a series resistor to it.")
        } else {
            "Check the circuit for unrealistic values.".to_string()
        };
        let mut at = Vec::new();
        for &i in &worst {
            at.extend(self.parts[i].pins.first().copied());
        }
        let mut d = Diag::error(codes::E_NEWTON, msg, fix).with_parts(names).with_at(at);
        d.time = t;
        d
    }

    /// The operating point of `c`, the circuit of this engine. With `from_rest` it starts where a short transient from rest arrives, on an
    /// engine of its own, as ngspice's last try does: capacitors and inductors walk hard limits and switches to a state that
    /// gmin and source stepping jump over. The result is a full DC solution, not the end of the transient.
    pub fn op_in(&mut self, c: &Circuit) -> Result<&'static str, Diag> {
        if !self.opts.from_rest {
            return self.op();
        }
        let mut why = None;
        for stop in [1e-5, 1e-3] {
            let mut e = Engine::new(c).map_err(|mut d| d.remove(0))?;
            e.opts = self.opts.clone();
            e.uic_start();
            e.start_tran(stop / 20.0);
            let mut steps = 0;
            let ran = loop {
                if e.t >= stop {
                    break Ok(());
                }
                // 60 to 110 steps are usual
                if steps == 1000 {
                    break Err(e.newton_diag(Some(e.t), None));
                }
                if let Err(d) = e.step() {
                    break Err(d);
                }
                steps += 1;
            };
            let r = ran.and_then(|_| {
                self.x.copy_from_slice(&e.x);
                self.op_from(true)
            });
            match r {
                Ok(_) => return Ok("transient"),
                Err(d) => why = Some(d),
            }
        }
        Err(why.unwrap_or_else(|| self.newton_diag(None, None)))
    }

    /// DC operating point. On success `x` holds the solution and states are frozen.
    pub fn op(&mut self) -> Result<&'static str, Diag> {
        match self.op_from(false) {
            Err(d) if d.code == codes::E_SINGULAR && self.node_shunt == 0.0 => {
                // a node held only by open / no-model pins and capacitors: retry with gmin from
                // every node to ground (ngspice rshunt) and say so
                // 1 nS (1 GOhm, ngspice rshunt range): 1 pS sits below the LU pivot threshold next
                // to a closed 1 mOhm link and the island stays singular
                self.node_shunt = self.opts.gmin.max(1e-9);
                let r = self.op_from(false);
                if r.is_ok() {
                    self.diags.push(
                        Diag::warning(
                            "W_GMIN_SHUNT",
                            format!("{} Solved with {} from every node to ground.", d.message, eng(self.node_shunt, "S")),
                            d.fix.clone(),
                        )
                        .with_parts(d.parts.clone())
                        .with_at(d.at.clone()),
                    );
                } else {
                    self.node_shunt = 0.0;
                    // with the shunt the system is regular: report what failed then (Newton),
                    // it names the part that really stops the solve
                    return match r {
                        Err(d2) if d2.code != codes::E_SINGULAR => Err(d2),
                        _ => Err(d),
                    };
                }
                r
            }
            r => r,
        }
    }

    /// Newton, then gmin stepping, source stepping and pseudo-transient continuation, from
    /// `start` (`cold`: devices take their initial junction guesses). The solution is in `xg`.
    fn dc_solve(&mut self, start: Vec<f64>, cold: bool) -> Result<&'static str, Diag> {
        let r = self.dc_solve_with(start.clone(), cold);
        // a small circuit whose DC point the sparse LU (static pivot order) cannot finish: retry with the
        // dense LU (partial pivoting on every factorization) and keep it. pi-controller-opamp's DC sweep
        // (op-amp saturated at -15 V, no DC feedback) stopped with E_NEWTON at 1.27 V on the sparse LU
        if r.is_err() && self.lu.n() < SPARSE_DC_FALLBACK && matches!(self.lu, Lu::Sparse(_)) {
            self.lu = Lu::new_dense(self.lu.n(), &self.pat);
            self.lu_key = None;
            if let Ok(m) = self.dc_solve_with(start, cold) {
                return Ok(m);
            }
        }
        r
    }

    fn dc_solve_with(&mut self, start: Vec<f64>, cold: bool) -> Result<&'static str, Diag> {
        let warm = !cold;
        let g0 = self.opts.gmin;
        let itl = self.opts.itl_dc;
        let patient = self.opts.patient;
        let mut method = "";
        // with `past_singular` the ladder goes on after a singular matrix; the first one is the message when no point is found
        let past = self.opts.past_singular;
        let mut singular: Option<Diag> = None;
        // 1. plain Newton
        self.xg.copy_from_slice(&start);
        match self.newton(Mode::Dc, 0.0, 0.0, false, 1.0, 0.0, itl, !warm) {
            Ok(_) => method = "newton",
            Err(NewtonFail::Singular(s)) => {
                let d = self.singular_diag(s, None);
                if !past {
                    return Err(d);
                }
                singular = Some(d);
            }
            Err(NewtonFail::NoConv) => {}
        }
        // 2. gmin stepping
        if method.is_empty() {
            self.xg.copy_from_slice(&start);
            let mut gmin: f64 = 1e-2;
            let mut ok = true;
            let mut first = true;
            let mut factor = 10.0;
            // The factor of the last reduction of gmin. The patient solve goes back by it after a failure and grows it as a power, as
            // ngspice does. Growing it by 1.5 and going back by the grown one put gmin above the last solution again, up to 600 times
            // at the same fold: 200 000 iterations, 21 s in AD8250 with its supplies open, and nothing left for the steps after it.
            // The first solve keeps its path, so a circuit that solves there keeps its result.
            let mut step = factor;
            let mut good = self.xg.clone();
            let mut tries = 0;
            let mut shunt = false;
            loop {
                tries += 1;
                if tries > if patient { 600 } else { 200 } {
                    ok = false;
                    break;
                }
                match self.newton(Mode::Dc, 0.0, 0.0, false, 1.0, gmin.max(g0), itl, first) {
                    Ok(_) => {
                        first = false;
                        good.copy_from_slice(&self.xg);
                        if gmin <= g0 {
                            // final solve without the stepping conductance; if that fails keep the
                            // solution with gmin (1e-12 S) from every net to ground (ngspice rshunt)
                            if let Err(e) = self.newton(Mode::Dc, 0.0, 0.0, false, 1.0, 0.0, itl, false) {
                                // singular from the start and singular here: the net has no DC path at all
                                if let (NewtonFail::Singular(_), Some(d)) = (e, &singular) {
                                    return Err(d.clone());
                                }
                                self.xg.copy_from_slice(&good);
                                shunt = true;
                            }
                            break;
                        }
                        gmin /= factor;
                        step = factor;
                        factor = if patient { factor * factor.sqrt() } else { factor * 1.5 }.min(10.0);
                    }
                    Err(e) => {
                        if let NewtonFail::Singular(s) = e {
                            let d = self.singular_diag(s, None);
                            if !past {
                                return Err(d);
                            }
                            singular.get_or_insert(d);
                        }
                        if first {
                            gmin *= 10.0;
                            if gmin > 1.0 {
                                ok = false;
                                break;
                            }
                            self.xg.copy_from_slice(&start);
                            continue;
                        }
                        self.xg.copy_from_slice(&good);
                        if patient {
                            factor = step;
                        }
                        gmin *= factor;
                        factor = factor.sqrt();
                        if factor < if patient { 1.000001 } else { 1.0001 } {
                            ok = false;
                            break;
                        }
                        gmin /= factor;
                        step = factor;
                    }
                }
            }
            if ok {
                method = if shunt { "gmin-shunt" } else { "gmin" };
                if shunt {
                    self.node_shunt = g0;
                    self.diags.push(Diag::warning(
                        "W_GMIN_SHUNT",
                        format!("The operating point converged only with {} from every net to ground. Nets held only by open or no-model pins sit near 0 V.", eng(g0, "S")),
                        "Give the open nets a DC path: a resistor, or a model for their ICs.",
                    ));
                }
            }
        }
        // 3. source stepping
        if method.is_empty() {
            self.xg.iter_mut().for_each(|v| *v = 0.0);
            let mut ok = false;
            if self.newton(Mode::Dc, 0.0, 0.0, false, 0.0, 0.0, itl, true).is_ok() {
                let mut f: f64 = 0.0;
                let mut df: f64 = 0.1;
                let mut good = self.xg.clone();
                let mut tries = 0;
                loop {
                    tries += 1;
                    if tries > if patient { 1200 } else { 400 } || df < if patient { 1e-9 } else { 1e-5 } {
                        break;
                    }
                    let fn_ = (f + df).min(1.0);
                    match self.newton(Mode::Dc, 0.0, 0.0, false, fn_, 0.0, itl, false) {
                        Ok(_) => {
                            f = fn_;
                            good.copy_from_slice(&self.xg);
                            if f >= 1.0 {
                                ok = true;
                                break;
                            }
                            df *= 1.5;
                        }
                        Err(e) => {
                            if let NewtonFail::Singular(s) = e {
                                let d = self.singular_diag(s, None);
                                if !past {
                                    return Err(d);
                                }
                                singular.get_or_insert(d);
                            }
                            self.xg.copy_from_slice(&good);
                            df *= 0.25;
                        }
                    }
                }
            }
            if ok {
                method = "source";
            }
        }
        // 4. pseudo-transient continuation (ngspice optran-like): every node is tied to the
        // previous solution through a conductance that shrinks as the solves get easy, so
        // behavioural parts with flat saturated regions walk to the solution instead of
        // bouncing between their clamps
        if method.is_empty() {
            self.xg.iter_mut().for_each(|v| *v = 0.0);
            let mut g: f64 = 1.0;
            let mut good = self.xg.clone();
            let mut first = true;
            for _ in 0..if patient { 1800 } else { 600 } {
                self.ptran_ref = Some(good.clone());
                match self.newton(Mode::Dc, 0.0, 0.0, false, 1.0, g, itl, first) {
                    Ok(it) => {
                        first = false;
                        good.copy_from_slice(&self.xg);
                        if g < 1e-12 {
                            self.ptran_ref = None;
                            if self.newton(Mode::Dc, 0.0, 0.0, false, 1.0, 0.0, itl, false).is_ok() {
                                method = "pseudo-transient";
                            }
                            break;
                        }
                        g *= if it < 6 { 0.2 } else { 0.7 };
                    }
                    Err(NewtonFail::Singular(_)) | Err(NewtonFail::NoConv) => {
                        self.xg.copy_from_slice(&good);
                        g *= 4.0;
                        if g > if patient { 1e6 } else { 1e3 } {
                            break;
                        }
                    }
                }
            }
            self.ptran_ref = None;
        }
        if method.is_empty() {
            return Err(singular.unwrap_or_else(|| self.newton_diag(None, None)));
        }
        Ok(method)
    }

    /// DC operating point; `warm` starts from the present `x`.
    /// Load every device once more at the converged DC solution, so the charges and flux states the transient starts from are
    /// those of the solution itself. The last Newton load can sit at a limited voltage (a MOSFET's drain stepping 0 -> 5 V
    /// is held to 4 V by `limvds`; when nothing but a junction capacitor feels the difference the iteration counts as
    /// converged), and the first transient step then saw the capacitor charge jump by the missing volt: a 0.7 V dip on the
    /// drain of a MOSFET with a 0.15 pF drain-bulk capacitor at 5 V, 0.1 ns long, that ngspice does not have.
    fn reload_at_solution(&mut self) {
        for _ in 0..3 {
            self.vals.iter_mut().for_each(|v| *v = 0.0);
            self.rhs.iter_mut().for_each(|v| *v = 0.0);
            let mut cx = LoadCtx {
                x: &self.xg,
                m: crate::par::Stamps::direct(&mut self.vals),
                rhs: crate::par::Stamps::direct(&mut self.rhs),
                st: crate::par::StView::of(&mut self.st),
                mode: Mode::Dc,
                t: 0.0,
                h: 0.0,
                ag0: 0.0,
                trap: false,
                gear: [0.0, 0.0],
                srcfact: 1.0,
                gmin: self.opts.gmin,
                fine_fd: self.opts.patient,
                noncon: false,
                init: false,
                pred: false,
                uic: false,
                max_step: self.max_step,
            };
            for (i, d) in self.devs.iter_mut().enumerate() {
                if reload_kind(&self.parts[i].kind) || self.st_devs.binary_search(&i).is_ok() {
                    d.load(&mut cx);
                }
            }
            if !cx.noncon {
                break;
            }
        }
    }

    fn warn_dc_cycle(&mut self, who: &[usize]) {
        if self.diags.iter().any(|d| d.code == "W_DC_CYCLE") {
            return;
        }
        let ids: Vec<String> = who.iter().map(|&i| self.parts[i].id.clone()).collect();
        let text = format!("{} keep switching at the DC point: no stable DC state. The point uses the last state.", crate::checks::join_and(&ids));
        self.diags.push(Diag::warning("W_DC_CYCLE", text, "Use a transient analysis, or break the feedback loop for DC.").with_parts(ids));
    }

    pub fn op_from(&mut self, warm: bool) -> Result<&'static str, Diag> {
        let itl = self.opts.itl_dc;
        let start: Vec<f64> = if warm { self.x.clone() } else { vec![0.0; self.x.len()] };
        let method = self.dc_solve(start, !warm)?;
        self.reload_at_solution();
        self.x.copy_from_slice(&self.xg);
        self.x_prev.copy_from_slice(&self.xg);
        self.st.freeze();
        self.t = 0.0;
        self.order1 = true;
        self.npts = 0;
        self.times = [0.0; 4];
        // discrete devices settle: accept, re-solve while any state changes. A set of states seen
        // before is a cycle (a comparator and the switch it drives in a relaxation oscillator has no
        // stable DC point): stop there with a warning instead of 20 rounds of the full ladder (a DC
        // sweep of voltage-to-frequency-integrator spent 110 000 Newton iterations per point on it)
        // the states the solve above used count as seen: A -> B -> A is caught after one re-solve
        let mut seen: Vec<Vec<f64>> = vec![self.devs.iter().flat_map(|d| d.save()).collect()];
        // a DC accept settles discrete states; no change here restarts an integration (the flag is read in `step` only)
        let smooth = std::cell::Cell::new(false);
        // the parts that changed in the last round: any left after 20 rounds have not settled
        let mut last: Vec<usize> = Vec::new();
        for _round in 0..20 {
            let a = AcceptCtx { x: &self.x, x_prev: &self.x_prev, st: &self.st, t: 0.0, t_prev: 0.0, dc: true, uic: false, smooth: &smooth };
            let mut changed = false;
            // a device can change a state it does not save (a gate driver, a switch block, a package that holds one), or save a
            // voltage it sampled, which differs in its last digits from round to round (an ADC): the saved
            // states then stay as they were, and that is no cycle
            let mut unseen = false;
            let mut who = Vec::new();
            for (i, d) in self.devs.iter_mut().enumerate() {
                let before = d.save();
                if d.accept(&a) {
                    changed = true;
                    unseen |= same_state(&d.save(), &before);
                    who.push(i);
                }
            }
            if !changed {
                last.clear();
                break;
            }
            let sig: Vec<f64> = self.devs.iter().flat_map(|d| d.save()).collect();
            if !sig.is_empty() && !unseen && seen.contains(&sig) {
                // the point is the solution of the states before this accept: put the devices back in them, so their
                // pin currents, powers and the transient's start agree with the node voltages (HX4-9: a 555 astable
                // reported out +0.709 A, dis +0.900 A and 13.2 W, the currents of the flipped state at the old voltages)
                if let Some(prev) = seen.last() {
                    let mut k = 0;
                    for d in self.devs.iter_mut() {
                        let n = d.save().len();
                        if n > 0 && k + n <= prev.len() {
                            d.restore(&prev[k..k + n]);
                        }
                        k += n;
                    }
                }
                self.warn_dc_cycle(&who);
                last.clear();
                break;
            }
            let idle = unseen && seen.last().is_some_and(|q| same_state(q, &sig));
            seen.push(sig);
            last = who;
            self.xg.copy_from_slice(&self.x);
            match self.newton(Mode::Dc, 0.0, 0.0, false, 1.0, 0.0, itl, false) {
                Ok(_) => {}
                Err(NewtonFail::Singular(s)) => return Err(self.singular_diag(s, None)),
                Err(NewtonFail::NoConv) => {
                    // a discrete state change (a switch turning on) can be a big step: use the
                    // full ladder from the present point, then from zero
                    let x0 = self.x.clone();
                    if self.dc_solve(x0, false).is_err() {
                        self.dc_solve(vec![0.0; self.x.len()], true)?;
                    }
                }
            }
            // some parts report a change at every DC step (a controller, a stepper driver): where no saved state and no voltage
            // moves any more, the point is settled
            let still = idle && self.x.iter().zip(&self.xg).all(|(a, b)| unmoved(*a, *b));
            self.x.copy_from_slice(&self.xg);
            self.x_prev.copy_from_slice(&self.xg);
            self.st.freeze();
            if still {
                last.clear();
                break;
            }
        }
        if !last.is_empty() {
            self.warn_dc_cycle(&last);
        }
        self.collect_dev_diags();
        self.record_digital();
        Ok(method)
    }

    /// ngspice `.tran ... uic`: no operating point; every node starts at 0 V,
    /// capacitors and inductors with `ic` start at their initial condition
    /// (others at 0) and the first time point is solved from there.
    pub fn uic_start(&mut self) {
        let zero = vec![0.0; self.x.len()];
        self.t = 0.0;
        self.init_from_mode(&zero, true);
        self.times = [0.0; 4];
        let smooth = std::cell::Cell::new(false);
        let a = AcceptCtx { x: &self.x, x_prev: &self.x_prev, st: &self.st, t: 0.0, t_prev: 0.0, dc: true, uic: true, smooth: &smooth };
        for d in self.devs.iter_mut() {
            d.accept(&a);
        }
        self.record_digital();
    }

    /// Initialize from a given guess without solving (Live::edit).
    pub fn init_from(&mut self, x: &[f64]) {
        self.init_from_mode(x, false)
    }

    /// `uic`: capacitors / inductors with `ic` record that initial condition (`.tran ... uic`);
    /// otherwise every state records the charge / flux of the given solution.
    fn init_from_mode(&mut self, x: &[f64], uic: bool) {
        self.x.copy_from_slice(x);
        self.xg.copy_from_slice(x);
        self.x_prev.copy_from_slice(x);
        // one load in DC mode records charges for the given voltages
        self.vals.iter_mut().for_each(|v| *v = 0.0);
        self.rhs.iter_mut().for_each(|v| *v = 0.0);
        let mut cx = LoadCtx {
            x: &self.xg,
            m: crate::par::Stamps::direct(&mut self.vals),
            rhs: crate::par::Stamps::direct(&mut self.rhs),
            st: crate::par::StView::of(&mut self.st),
            mode: Mode::Dc,
            t: self.t,
            h: 0.0,
            ag0: 0.0,
            trap: false,
            gear: [0.0, 0.0],
            srcfact: 1.0,
            gmin: self.opts.gmin,
            fine_fd: self.opts.patient,
            noncon: false,
            init: false,
            pred: false,
            uic,
            max_step: self.max_step,
        };
        for d in self.devs.iter_mut() {
            d.load(&mut cx);
        }
        self.st.freeze();
        self.order1 = true;
        self.npts = 0;
        self.times = [self.t; 4];
    }

    fn collect_dev_diags(&mut self) {
        for (i, d) in self.devs.iter_mut().enumerate() {
            let v = d.take_diags();
            if !v.is_empty() {
                self.diags.extend(v);
            }
            for line in d.take_log() {
                if self.logs.len() < 10_000 {
                    self.logs.push((self.t, self.parts[i].id.clone(), line));
                }
            }
        }
    }

    /// Record digital values that changed (all of them on the first call).
    pub fn record_digital(&mut self) {
        if self.has_digital.is_empty() {
            return;
        }
        let mut k = 0;
        let first = self.dig_last.is_empty();
        for &i in &self.has_digital {
            self.dig_buf.clear();
            self.devs[i].digital(&mut self.dig_buf);
            for v in &self.dig_buf {
                if first {
                    self.dig_last.push(v.value);
                    self.digital_log.push((self.t, k, v.value));
                } else if k < self.dig_last.len() && self.dig_last[k] != v.value {
                    self.dig_last[k] = v.value;
                    self.digital_log.push((self.t, k, v.value));
                }
                k += 1;
            }
        }
    }

    /// A device changed a discrete state outside a step (the MCU debugger resumed a program at the present time): the
    /// same restart as after `accept` reported a change, so the next step does not integrate across the new edge.
    /// Also takes the device's diagnostics, Console lines and digital values.
    pub fn after_device_change(&mut self, changed: bool) {
        self.collect_dev_diags();
        self.record_digital();
        if changed {
            self.order1 = true;
            self.npts = 0;
            let mut hn = self.h.min(self.h_last.max(EVENT_TOL));
            let nb = self.next_breakpoint();
            if nb.is_finite() {
                hn = hn.min(0.1 * (nb - self.t)).max(EVENT_TOL.min(nb - self.t));
            }
            self.h = hn.max(self.delmin);
        }
    }

    fn next_breakpoint(&self) -> f64 {
        let t = self.t;
        let after = t + 1e-15 + t.abs() * 1e-13;
        let mut b = if self.stop_bp > after { self.stop_bp } else { f64::INFINITY };
        for &i in &self.bp_devs {
            let x = self.devs[i].next_breakpoint(after);
            // a breakpoint that does not lie ahead (round-off of a period far below the time
            // resolution) would pin every step to the minimum: ignore it
            if x < b && x >= after {
                b = x;
            }
        }
        b
    }

    /// Smallest `max_step` any device asks for, and the id of that part.
    pub fn device_max_step(&self) -> (f64, Option<&str>) {
        let mut best = (f64::INFINITY, None);
        for (i, d) in self.devs.iter().enumerate() {
            let m = d.max_step();
            if m < best.0 {
                best = (m, Some(self.parts[i].id.as_str()));
            }
        }
        best
    }

    /// The part with the nearest future breakpoint (or smallest max step): the one that keeps the steps short.
    pub fn stepping_limiter(&self) -> Option<&str> {
        let t = self.t;
        let mut best: Option<(f64, usize)> = None;
        for &i in &self.bp_devs {
            let b = self.devs[i].next_breakpoint(t + 1e-15 + t.abs() * 1e-13) - t;
            if best.is_none_or(|(m, _)| b < m) {
                best = Some((b, i));
            }
        }
        for (i, d) in self.devs.iter().enumerate() {
            let m = d.max_step();
            if m.is_finite() && best.is_none_or(|(b, _)| m < b) {
                best = Some((m, i));
            }
        }
        best.map(|(_, i)| self.parts[i].id.as_str())
    }

    pub(crate) fn effective_max(&self) -> f64 {
        self.max_step.min(self.dev_max_step)
    }

    /// Smallest dynamic step limit of the devices that have one, from the present point.
    fn step_limit(&self) -> f64 {
        self.limit_devs.iter().map(|&i| self.devs[i].step_limit(self.t)).fold(f64::INFINITY, f64::min)
    }

    /// Prepare the first transient step after `op`/`init_from` (no stop time known: live view).
    pub fn start_tran(&mut self, max_step: f64) {
        self.start_tran_until(max_step, f64::INFINITY);
    }

    /// Prepare the first transient step like ngspice's DCtran: delta =
    /// min(tstop/100, tstep)/10 with tstep = max step, then (t = 0 is a
    /// breakpoint) delta = min(delta, 0.1 min(saveDelta, next break)), and
    /// /10 on the very first point; order 1; no truncation check on it.
    pub fn start_tran_until(&mut self, max_step: f64, stop: f64) {
        self.max_step = if max_step > 0.0 { max_step } else { f64::INFINITY };
        let ms = self.effective_max();
        let tstep = if ms.is_finite() { ms } else if stop.is_finite() { stop / 50.0 } else { 1e-6 };
        let mut delta = (if stop.is_finite() { stop / 100.0 } else { f64::INFINITY }).min(tstep) / 10.0;
        self.save_delta = if stop.is_finite() { stop / 50.0 } else { tstep };
        let nb = self.next_breakpoint();
        let gap = if nb.is_finite() { nb - self.t } else { f64::INFINITY };
        delta = delta.min(0.1 * self.save_delta.min(gap));
        delta /= 10.0;
        self.h = delta.max(1e-18);
        self.delmin = if ms.is_finite() { (1e-11 * ms).min(self.opts.hmin) } else { self.opts.hmin };
        self.order1 = true;
        self.npts = 0;
        self.gear_left = 0;
        self.ring = RingLog::default();
        self.ring_run.clear();
        self.ring_peak.clear();
        self.ring_prev.clear();
        self.ring_amp.clear();
    }

    /// Change the max step (live dt edit).
    /// The devices' own step limits again (a sine's 20 steps a cycle, a pulse's period), after parameters changed in place:
    /// without it a live frequency edit kept the old limit (a 50 Hz sine raised to 6 MHz stepped as if it were 50 Hz).
    pub fn refresh_dev_max_step(&mut self) {
        self.dev_max_step = self.devs.iter().map(|d| d.max_step()).fold(f64::INFINITY, f64::min);
        let ms = self.max_step;
        self.set_max_step(if ms.is_finite() { ms } else { 0.0 });
    }

    pub fn set_max_step(&mut self, max_step: f64) {
        self.max_step = if max_step > 0.0 { max_step } else { f64::INFINITY };
        self.h = self.h.min(self.effective_max());
        let ms = self.effective_max();
        self.delmin = if ms.is_finite() { (1e-11 * ms).min(self.opts.hmin) } else { self.opts.hmin };
    }

    /// LTE-based step proposal for the step just solved (h), ngspice CKTterr:
    /// order 1 (backward Euler) needs two past points, order 2 (trapezoidal)
    /// three. Returns INFINITY when there is not enough history.
    fn lte_step(&mut self, h: f64, trap: bool) -> f64 {
        let ns = self.st.kind.len();
        let need = if trap { 2 } else { 1 };
        if ns == 0 || self.npts < need {
            self.lte_dev = None;
            return f64::INFINITY;
        }
        let o = &self.opts;
        let tn = self.t + h;
        let ts = [tn, self.times[0], self.times[1], self.times[2]];
        let mut best = f64::INFINITY;
        let mut who = None;
        for i in 0..ns {
            let q = [self.st.q[0][i], self.st.q[1][i], self.st.q[2][i], self.st.q[3][i]];
            let c0 = self.st.c[0][i];
            let c1 = self.st.c[1][i];
            // cktterr.c: volttol = abstol + reltol max(|ccap0|, |ccap1|) for charges and fluxes alike
            let tol = self.solve_noise * (o.abstol + o.reltol * c0.abs().max(c1.abs())).max(o.reltol * q[0].abs().max(q[1].abs()).max(o.chgtol) / h);
            // divided differences
            let d1 = [(q[0] - q[1]) / (ts[0] - ts[1]), (q[1] - q[2]) / (ts[1] - ts[2]), (q[2] - q[3]) / (ts[2] - ts[3])];
            let d2a = (d1[0] - d1[1]) / (ts[0] - ts[2]);
            let hn = if trap {
                let d2b = (d1[1] - d1[2]) / (ts[1] - ts[3]);
                let d3 = (d2a - d2b) / (ts[0] - ts[3]);
                // trapCoeff[1] = 1/12, del = sqrt(trtol tol / max(abstol, f |dd3|))
                // BDF2's error constant at a constant step is 2/9 against the trapezoidal rule's 1/12
                let e = (d3.abs() / 12.0 * if self.gear2 || self.gear_left > 0 { 8.0 / 3.0 } else { 1.0 }).max(o.abstol);
                if !e.is_finite() {
                    continue;
                }
                (o.trtol * tol / e).sqrt()
            } else {
                let e = (0.5 * d2a.abs()).max(o.abstol);
                if !e.is_finite() {
                    continue;
                }
                o.trtol * tol / e
            };
            if hn < best {
                best = hn;
                who = Some(self.st.owner[i]);
            }
        }
        self.lte_dev = who;
        best
    }

    /// The trapezoidal ringing guard, at the acceptance of a step (`trap`: the step used the trapezoidal rule; the states
    /// still hold its derivative in `c[0]` and the previous step's in `c[1]`).
    ///
    /// The trapezoidal rule is A-stable but not L-stable: a stiff mode (a junction or MOSFET capacitance across a
    /// conducting junction, a switch node driving an inductor) multiplies by about -1 every step instead of dying out.
    /// The truncation check does not see it, since the alternating current sets its own tolerance (reltol |dq/dt|).
    /// That alternation is no part of the circuit: in a regulator it feeds the loop (the interleaved buck's 5 kHz limit
    /// cycle at a 20 ns step, 31 mV where Gear-2 and ngspice settle). A state rings here when its derivative reverses
    /// direction at every accepted trapezoidal step (a zig-zag around whatever mean it has, larger than a floor) for
    /// `RING_RUN` steps in a row: a signal the steps resolve never does that, only an oscillation of two steps' period,
    /// numerical or a real ring far too fast for the step. Then the next `RING_GEAR_STEPS` steps use Gear-2 (BDF2,
    /// L-stable: it takes a stiff mode to nothing), as Simulate's ngspice path re-runs a ringing run with Gear, and the
    /// trapezoidal rule resumes. The state history serves both rules, so the switch needs no restart.
    fn watch_ringing(&mut self, trap: bool, t: f64) {
        let ns = self.st.kind.len();
        if self.ring_run.len() != ns {
            self.ring_run = vec![0; ns];
            self.ring_peak = vec![0.0; ns];
            self.ring_prev = self.st.c[1].clone();
            self.ring_amp = vec![0.0; ns];
        }
        if !trap {
            self.ring_run.iter_mut().for_each(|r| *r = 0);
            self.ring_amp.iter_mut().for_each(|r| *r = 0.0);
            self.ring_prev.copy_from_slice(&self.st.c[1]);
            return;
        }
        let mut hit = None;
        for i in 0..ns {
            let (c0, c1, c2) = (self.st.c[0][i], self.st.c[1][i], self.ring_prev[i]);
            self.ring_prev[i] = c1;
            let pk = &mut self.ring_peak[i];
            *pk = pk.max(c0.abs());
            let floor = match self.st.kind[i] {
                StKind::Charge => RING_FLOOR_I,
                StKind::Flux => RING_FLOOR_V,
            }
            .max(RING_REL * *pk);
            // a zig-zag: the derivative reverses direction at this point (around whatever mean it has), by more than the
            // floor; for c = m + a (-1)^n the zig-zag (d1 - d2) / 4 is a
            let (d1, d2) = (c0 - c1, c1 - c2);
            let amp = 0.25 * (d1 - d2).abs();
            let last = std::mem::replace(&mut self.ring_amp[i], 0.0);
            if d1 * d2 < 0.0 && amp > floor {
                self.ring_amp[i] = amp;
                // A zig-zag that grows is an unstable mode, not a stiff one: the trapezoidal rule turns e^(lambda t) with
                // lambda h > 2 into a growing alternation, and it is that growth that starts an oscillator from its
                // equilibrium (a joule thief at a 1 us step). Gear-2 would damp it (BDF2 is stable far into the right
                // half plane) and the oscillator would never start: only a zig-zag that does not grow is counted.
                let r = &mut self.ring_run[i];
                *r = if *r > 0 && amp > last { 0 } else { r.saturating_add(1) };
                if *r >= RING_RUN && hit.is_none() {
                    hit = Some(i);
                }
            } else {
                self.ring_run[i] = 0;
            }
        }
        if let Some(i) = hit {
            self.ring_run.iter_mut().for_each(|r| *r = 0);
            self.gear_left = RING_GEAR_STEPS;
            if self.ring.windows == 0 {
                self.ring.first = t;
                self.ring.part = Some(self.st.owner[i]);
            }
            self.ring.windows += 1;
            self.ring.last = t;
            if self.ring_note_once && self.ring.windows == 1 {
                if let Some(d) = self.ring_note(self.steps) {
                    self.diags.push(d);
                }
            }
        }
    }

    /// The guard's note for a run in which it opened a window (None when it did not), `steps` the run's accepted steps.
    pub fn ring_note(&self, steps: u64) -> Option<Diag> {
        let r = &self.ring;
        if r.windows == 0 {
            return None;
        }
        let who = r.part.map(|p| format!(" (first in {})", self.parts[p].id)).unwrap_or_default();
        let more = if r.windows > 1 {
            format!(
                " It happened {} times between {} and {}: {} Gear steps in all, {:.1} % of the {} steps.",
                r.windows,
                eng(r.first, "s"),
                eng(r.last, "s"),
                r.gear_steps,
                100.0 * r.gear_steps as f64 / steps.max(1) as f64,
                steps
            )
        } else {
            String::new()
        };
        let d = Diag::warning(
            "W_TRAP_GEAR",
            format!(
                "Trapezoidal ringing detected at {}{who}: switched to Gear for {RING_GEAR_STEPS} steps.{more} A stiff node alternates from step to step instead of settling. That is numerical, not the circuit.",
                eng(r.first, "s")
            ),
            "Nothing to do. To always use Gear, set the integration method in Setup (F6).",
        );
        Some(match r.part {
            Some(p) => d.with_parts(std::iter::once(self.parts[p].id.clone())),
            None => d,
        })
    }

    /// The step of the jump (see `step`): the full step, shortened to the next breakpoint (a source edge, the stop
    /// time) when that lies within it, so that the jump lands on it like any other step. Returns the length and
    /// whether it ends on the breakpoint.
    fn jump_step(&mut self, h_first: f64, bp: f64) -> (f64, bool) {
        if bp.is_finite() && self.t + h_first >= bp - 1e-15 * (1.0 + bp.abs()) {
            self.save_delta = h_first;
            (bp - self.t, true)
        } else {
            (h_first, false)
        }
    }

    /// Advance one accepted step (with internal retries), following ngspice
    /// DCtran: land exactly on breakpoints (saving the step), truncation
    /// check on every step but the first, reject to the LTE proposal,
    /// Newton failure divides the step by 8 and drops to order 1, growth
    /// limited to 2x, order raised to 2 only when the order-2 estimate
    /// allows a longer step, after a breakpoint order 1 and
    /// delta = min(delta, 0.1 min(saveDelta, gap to the next break)).
    pub fn step(&mut self) -> Result<(), Diag> {
        let ms = self.effective_max().min(self.step_limit());
        let mut h = self.h.min(ms);
        let bp = self.next_breakpoint();
        let mut hit_bp = false;
        if bp.is_finite() && self.t + h >= bp - 1e-15 * (1.0 + bp.abs()) {
            self.save_delta = h;
            h = bp - self.t;
            hit_bp = true;
        } else if bp.is_finite() && self.t + 2.0 * h > bp {
            // XSPICE/ngspice: split the remaining gap in two instead of a tiny leftover step
            h = 0.5 * (bp - self.t);
        }
        let mut at_min = false;
        // the last step the truncation check turned down although Newton had solved it, and whether it is now taken anyway
        let mut lte_back: Option<f64> = None;
        let mut forced = false;
        // A state that must jump (a regenerative pair of transistors without junction capacitance flipping: an astable
        // multivibrator of generic transistors) has no solution near the old one at any small step: Newton cycled and the
        // step fell by 8 each time to 1e-15 s, where the matrix is round-off (E_SINGULAR; ngspice runs on). Instead of
        // failing there, one backward-Euler step of the largest size (up to 200 Newton iterations) jumps to the new state,
        // as a long step does in ngspice; the truncation check is skipped for it, as for any forced step. Only where the
        // step would otherwise end in an error: a tiny step that converges is taken as before.
        let h_first = ms;
        // the length of the jump step (h_first, or the gap to the next breakpoint when that is shorter)
        let mut jump_h = h_first;
        // the jump was cut to a breakpoint: if that shorter step does not converge, the full step is tried once as before
        let mut jump_cut = false;
        // a set iteration limit (Setup ITL4, a test that forces a failure) is kept: no jump then
        let mut jumped = self.opts.itl_tran != DEFAULT_ITL_TRAN;
        // the predicted start of this step did not converge: the exact start from then on (Engine::predictor)
        let mut pred_failed = false;
        loop {
            if h < self.delmin {
                if at_min {
                    return Err(self.timestep_diag(h));
                }
                at_min = true;
                h = self.delmin;
                hit_bp = false;
            }
            let tn = self.t + h;
            let order2 = !self.order1 && !self.force_be;
            // Gear-2 needs two accepted charges behind it; the first steps after a restart are backward Euler (as the
            // trapezoidal rule's are). A window of the ringing guard runs Gear-2 too.
            let use_gear = self.gear2 || self.gear_left > 0;
            let gear = order2 && use_gear && self.npts >= 2 && self.times[0] > self.times[1];
            let trap = order2 && !use_gear;
            self.gear_c = if gear {
                let h1 = self.times[0] - self.times[1];
                let rho = h / h1;
                [(1.0 + 2.0 * rho) / ((1.0 + rho) * h), -(1.0 + rho) / h, rho * rho / ((1.0 + rho) * h)]
            } else {
                [0.0; 3]
            };
            let jump_now = jumped && h == jump_h;
            // the Newton predictor (off unless asked for): start from the extrapolated point; a start that fails is
            // retried once from the accepted point at the same step before anything else happens
            let predicted = self.predictor && !pred_failed && !jump_now && self.pred_hold == 0 && self.can_predict();
            if predicted {
                self.predict(h);
            } else {
                self.xg.copy_from_slice(&self.x);
            }
            // a predicted start gets a short budget: one that is not near the answer goes back to the exact start soon
            let maxit = if jump_now { 200 } else if predicted { self.opts.itl_tran.min(PRED_MAXIT) } else { self.opts.itl_tran };
            let nr = self.newton(Mode::Tran, tn, h, trap, 1.0, 0.0, maxit, false);
            if predicted {
                self.pred_steps += 1;
                if nr.is_err() {
                    pred_failed = true;
                    self.pred_fallbacks += 1;
                    self.pred_hold = PRED_HOLD;
                    self.pred_first_fallback.get_or_insert(tn);
                    continue;
                }
            }
            match nr {
                Err(NewtonFail::Singular(s)) => {
                    // A step the truncation check turned down but Newton had solved, cut again and again until the matrix
                    // is singular at round-off (a buzzer's 29 uF motional capacitor next to its 0.1 mH inductor: C/h is
                    // 1e8 S at 6e-13 s and the inductor's flux, read from a solve with a condition number of 1e11, is
                    // noise): the step the check turned down is taken as it stands, like a Newton failure at that point.
                    if let Some(hb) = lte_back.take() {
                        h = hb;
                        forced = true;
                        hit_bp = false;
                        continue;
                    }
                    if jump_cut && h == jump_h {
                        (h, hit_bp, jump_h, jump_cut) = (h_first, false, h_first, false);
                        continue;
                    }
                    if !jumped && h < 1e-6 * h_first {
                        jumped = true;
                        (h, hit_bp) = self.jump_step(h_first, bp);
                        jump_h = h;
                        jump_cut = hit_bp;
                        forced = true;
                        self.order1 = true;
                        continue;
                    }
                    return Err(self.singular_diag(s, Some(tn)));
                }
                Err(NewtonFail::NoConv) => {
                    if let Some(hb) = lte_back.filter(|&hb| h < LTE_NEWTON_GAP * hb) {
                        h = hb;
                        forced = true;
                        lte_back = None;
                        hit_bp = false;
                        continue;
                    }
                    self.rejected += 1;
                    self.last_fail_devs = self.worst_devices();
                    if jump_cut && h == jump_h {
                        (h, hit_bp, jump_h, jump_cut) = (h_first, false, h_first, false);
                        continue;
                    }
                    if !jumped && h / 8.0 < self.delmin && h < 1e-6 * h_first {
                        jumped = true;
                        (h, hit_bp) = self.jump_step(h_first, bp);
                        jump_h = h;
                        jump_cut = hit_bp;
                        forced = true;
                        self.order1 = true;
                        continue;
                    }
                    h /= 8.0;
                    hit_bp = false;
                    self.order1 = true;
                    continue;
                }
                Ok(_) => {}
            }
            // events
            let ev = {
                // `event` only reads the point; the reported-change flag is for `accept`
                let smooth = std::cell::Cell::new(false);
                let a = AcceptCtx { x: &self.xg, x_prev: &self.x, st: &self.st, t: tn, t_prev: self.t, dc: false, uic: false, smooth: &smooth };
                self.devs.iter().any(|d| d.event(&a))
            };
            if ev && h > EVENT_TOL {
                self.rejected += 1;
                h = (h * 0.3).max(EVENT_TOL * 0.5);
                hit_bp = false;
                continue;
            }
            let hl = if forced { f64::INFINITY } else { self.lte_step(h, trap || gear) };
            if hl <= 0.9 * h && !ev && !at_min {
                self.rejected += 1;
                lte_back = Some(h);
                h = hl;
                hit_bp = false;
                continue;
            }
            // order for the next step (ngspice: try order 2, keep 1 unless it allows > 1.05 h)
            let mut hn = if forced { h } else { hl.min(2.0 * h) };
            let mut next_order1 = self.order1;
            if self.order1 && !self.force_be && !forced {
                let h2 = self.lte_step(h, true);
                if h2.is_finite() && h2 > 1.05 * h {
                    next_order1 = false;
                    hn = h2.min(2.0 * h);
                }
            }
            if self.npts == 0 {
                // first point after the DC point / a restart: no truncation check, keep delta (dctran.c "firsttime")
                hn = h;
                next_order1 = true;
            }
            // accept
            if self.ring_guard && !self.gear2 && !self.force_be {
                if self.gear_left > 0 && !trap {
                    // a step of the guard's window (Gear-2, or backward Euler after a restart: both damp)
                    self.gear_left -= 1;
                    if gear {
                        self.ring.gear_steps += 1;
                    }
                    self.watch_ringing(false, tn);
                } else {
                    self.watch_ringing(trap, tn);
                }
            }
            self.st.rotate();
            std::mem::swap(&mut self.x_prev, &mut self.x);
            self.x.copy_from_slice(&self.xg);
            let tp = self.t;
            self.t = if hit_bp { bp } else { tn };
            self.times = [self.t, self.times[0], self.times[1], self.times[2]];
            self.npts += 1;
            self.h_last = h;
            self.steps += 1;
            self.pred_hold = self.pred_hold.saturating_sub(1);
            let changed = {
                let smooth = std::cell::Cell::new(false);
                let a = AcceptCtx { x: &self.x, x_prev: &self.x_prev, st: &self.st, t: self.t, t_prev: tp, dc: false, uic: false, smooth: &smooth };
                let mut ch = false;
                // A change with any hard part restarts the integration. A change every device reports as smooth (a
                // digital output edge: an `Edge` ramp, continuous in value and slope) keeps the order and step history.
                let mut hard = false;
                for d in self.devs.iter_mut() {
                    smooth.set(false);
                    if d.accept(&a) {
                        ch = true;
                        hard |= !smooth.get();
                    }
                }
                ch && hard
            };
            self.collect_dev_diags();
            self.record_digital();
            self.order1 = next_order1;
            if hit_bp {
                // first point after a breakpoint: order 1, delta limited (dctran.c 580)
                self.order1 = true;
                let nb = self.next_breakpoint();
                let gap = if nb.is_finite() { nb - self.t } else { f64::INFINITY };
                hn = hn.min(0.1 * self.save_delta.min(gap));
            }
            if changed {
                // a device changed a discrete state without a smooth transition: restart integration without history
                // across it (a switch, a source step, a fuse blowing)
                self.order1 = true;
                self.npts = 0;
                hn = hn.min(h.max(EVENT_TOL));
                // at most a tenth of the way to the next breakpoint, at least EVENT_TOL (or the gap): with no breakpoint
                // ahead (the live view has no stop time) the floor holds the same, as Simulate's far stop breakpoint gives
                // it (LV-ID2 mcu-can-two-nodes: a restart from a 0.5 ns step went on at 0.5 ns live, 1 ns in Simulate)
                let nb = self.next_breakpoint();
                hn = hn.min(0.1 * (nb - self.t)).max(EVENT_TOL.min(nb - self.t));
            }
            hn = hn.min(ms);
            self.h = hn.max(self.delmin);
            return Ok(());
        }
    }

    /// The predictor has two accepted points of one integration segment to extrapolate from. Linear circuits solve
    /// in one step from any start, so they keep the exact start.
    fn can_predict(&self) -> bool {
        !self.all_linear && self.npts >= 1 && self.h_last > 0.0
    }

    /// `xg` = the accepted solution extrapolated linearly over the step `h` from the last two accepted points
    /// (ngspice's `xfact = delta / deltaOld[1]`).
    fn predict(&mut self, h: f64) {
        let r = h / self.h_last;
        self.xg[0] = 0.0;
        for k in 1..self.xg.len() {
            let (x, xp) = (self.x[k], self.x_prev[k]);
            let p = x + r * (x - xp);
            self.xg[k] = if p.is_finite() { p } else { x };
        }
    }

    /// The predictor's note at the end of a run: only when a predicted start failed somewhere and the exact start
    /// took over for those steps.
    pub fn pred_note(&self) -> Option<Diag> {
        if !self.predictor || self.pred_fallbacks == 0 {
            return None;
        }
        let at = self.pred_first_fallback.map(|t| format!(" (first at {})", eng(t, "s"))).unwrap_or_default();
        Some(Diag::warning(
            "W_PREDICTOR",
            format!(
                "Newton predictor: the predicted start did not converge at {} of {} steps{at}. Those steps restarted from the exact start.",
                self.pred_fallbacks, self.pred_steps
            ),
            "Nothing to do. Turn the Newton predictor off in the Simulate menu to always start exact.",
        ))
    }

    fn timestep_diag(&self, h: f64) -> Diag {
        let who: Vec<usize> = if !self.last_fail_devs.is_empty() {
            self.last_fail_devs.clone()
        } else {
            self.lte_dev.into_iter().collect()
        };
        let names: Vec<String> = who.iter().map(|&i| self.parts[i].id.clone()).collect();
        let desc = who.first().map(|&i| self.describe_dev(i, &self.xg)).unwrap_or_else(|| "no single device".into());
        let msg = format!(
            "The time step fell below {} at t = {}. Newton fails at {}.",
            eng(self.delmin.max(h), "s"),
            eng(self.t, "s"),
            desc
        );
        // an ideal source straight on a transistor gate makes the gate charge current unbounded
        let gate_src = who.iter().find_map(|&i| {
            let p = &self.parts[i];
            if !matches!(p.kind.as_str(), "nmos" | "pmos" | "igbt" | "njf" | "pjf") {
                return None;
            }
            let g = *p.nets.get(1)?;
            self.parts.iter().find(|q| matches!(q.kind.as_str(), "vcvs" | "vdc" | "vpulse" | "vsin" | "vpwl" | "vfunc" | "vsquare") && q.nets.iter().take(2).any(|&n| n == g && n != 0)).map(|q| (p.id.clone(), q.id.clone()))
        });
        let fix = match (gate_src, names.first()) {
            (Some((m, src)), _) => format!("{src} drives the gate of {m} directly (ideal source): add a gate resistor (1 Ω to 10 Ω) between them."),
            (None, Some(n)) => format!("Check {n}: add a series resistance or slow its edges."),
            (None, None) => "Increase rise and fall times of the sources.".into(),
        };
        let at: Vec<[i32; 2]> = who.iter().filter_map(|&i| self.parts[i].pins.first().copied()).collect();
        Diag::error(codes::E_TIMESTEP, msg, fix).with_parts(names).with_at(at).at_time(self.t)
    }

    /// Pin currents of every part at the accepted solution.
    pub fn pin_currents(&self) -> Vec<Vec<f64>> {
        let mut out = Vec::with_capacity(self.devs.len());
        for (i, d) in self.devs.iter().enumerate() {
            let mut v = vec![0.0; self.parts[i].nets.len()];
            d.pin_currents(&self.x, &self.st, &mut v);
            out.push(v);
        }
        out
    }

    pub fn pin_currents_into(&self, out: &mut Vec<Vec<f64>>) {
        out.resize(self.devs.len(), Vec::new());
        for (i, d) in self.devs.iter().enumerate() {
            let n = self.parts[i].nets.len();
            out[i].resize(n, 0.0);
            d.pin_currents(&self.x, &self.st, &mut out[i]);
        }
    }

    /// Pin 0 current of one part (for scope rows taken every step: pin_currents_into does every part).
    /// `buf` is scratch space, so a step allocates nothing.
    pub fn pin0_current(&self, part: usize, buf: &mut Vec<f64>) -> f64 {
        self.pin_current(part, 0, buf)
    }

    /// The current into pin `pin` of a part (NaN when the part or the pin does not exist): a current probe on the base
    /// or emitter of a transistor, not only pin 0.
    pub fn pin_current(&self, part: usize, pin: usize, buf: &mut Vec<f64>) -> f64 {
        let (Some(d), Some(p)) = (self.devs.get(part), self.parts.get(part)) else { return f64::NAN };
        buf.resize(p.nets.len(), 0.0);
        d.pin_currents(&self.x, &self.st, buf);
        buf.get(pin).copied().unwrap_or(f64::NAN)
    }

    /// E_NUMERIC naming the first part whose pin current (or a net voltage) is not a finite number:
    /// a model overflowed (parameters near 1e308 or 1e-308). Results never carry NaN silently.
    pub fn nonfinite_diag(&self, pin_i: &[Vec<f64>]) -> Option<Diag> {
        let at_t = |d: Diag| if self.t > 0.0 { d.at_time(self.t) } else { d };
        if let Some(n) = (1..self.nnodes).find(|&n| !self.x[n].is_finite()) {
            return Some(at_t(Diag::error(
                codes::E_NUMERIC,
                format!("The voltage of net {} is not a finite number.", self.net_names[n]),
                "Check parts on that net for values near 1e308 or 1e-308.",
            )));
        }
        for (i, pi) in pin_i.iter().enumerate() {
            if let Some(k) = pi.iter().position(|v| !v.is_finite()) {
                let p = &self.parts[i];
                return Some(at_t(
                    Diag::error(
                        codes::E_NUMERIC,
                        format!(
                            "The current of {} pin {} is not finite ({}). A parameter of {} is too large or too small.",
                            p.id,
                            p.pin_names.name(k),
                            pi[k],
                            p.id
                        ),
                        format!("Check the parameters of {} for values near 1e308 or 1e-308.", p.id),
                    )
                    .with_parts([p.id.clone()])
                    .with_at(p.pins.first().copied()),
                ));
            }
        }
        None
    }

    /// Power absorbed per part from pin currents.
    pub fn powers(&self, pin_i: &[Vec<f64>]) -> Vec<f64> {
        self.parts
            .iter()
            .zip(pin_i)
            .map(|(p, i)| p.nets.iter().zip(i).map(|(&n, &c)| self.x[n] * c).sum())
            .collect()
    }

    /// Readout names per part (asked once; the slots stay fixed).
    pub fn readout_names(&self) -> Vec<Vec<String>> {
        let mut buf = Vec::new();
        self.devs
            .iter()
            .map(|d| {
                buf.clear();
                d.readouts(&self.x, &mut buf);
                buf.iter().map(|(n, _)| n.to_string()).collect()
            })
            .collect()
    }

    /// The readout names `Engine::new(c).readout_names()` gives, without the matrix: the devices are built and set up
    /// (which fixes their unknowns), nothing is factored. None when a device cannot be built.
    pub fn readout_names_of(c: &Circuit) -> Option<Vec<Vec<String>>> {
        let mut devs: Vec<Box<dyn Device>> = Vec::with_capacity(c.parts.len());
        for p in &c.parts {
            let linked = crate::devices::ext::sensors::with_link(c, p);
            devs.push(crate::devices::build(linked.as_ref().unwrap_or(p)).ok()?);
        }
        let mut unk: Vec<UnkInfo> = c.nets.iter().enumerate().map(|(i, _)| UnkInfo { name: String::new(), is_current: false, part: None, net: Some(i) }).collect();
        let mut pat = Pattern::new();
        let mut st = States::default();
        for (i, d) in devs.iter_mut().enumerate() {
            let mut s = Setup { pat: &mut pat, unk: &mut unk, st: &mut st, part: i, id: &c.parts[i].id };
            d.setup(&mut s);
        }
        let x = vec![0.0; unk.len()];
        let mut buf = Vec::new();
        Some(
            devs.iter()
                .map(|d| {
                    buf.clear();
                    d.readouts(&x, &mut buf);
                    buf.iter().map(|(n, _)| n.to_string()).collect()
                })
                .collect(),
        )
    }

    /// Readout values of part `k` into `buf` (cleared first): (name, value) in the part's readout order.
    pub fn readouts_of(&self, k: usize, buf: &mut Vec<(&'static str, f64)>) {
        buf.clear();
        if let Some(d) = self.devs.get(k) {
            d.readouts(&self.x, buf);
        }
    }

    /// Readout values per part into `out` (sized like `readout_names`); `buf` is scratch.
    pub fn readouts_into(&self, out: &mut [Vec<f64>], buf: &mut Vec<(&'static str, f64)>) {
        for (k, d) in self.devs.iter().enumerate() {
            let Some(slot) = out.get_mut(k) else { break };
            if slot.is_empty() {
                continue;
            }
            buf.clear();
            d.readouts(&self.x, buf);
            for (j, v) in slot.iter_mut().enumerate() {
                *v = buf.get(j).map(|x| x.1).unwrap_or(f64::NAN);
            }
        }
    }

    /// Power per part into `out` (no allocation once sized).
    pub fn powers_into(&self, pin_i: &[Vec<f64>], out: &mut Vec<f64>) {
        out.resize(self.parts.len(), 0.0);
        for (k, (p, i)) in self.parts.iter().zip(pin_i).enumerate() {
            out[k] = p.nets.iter().zip(i).map(|(&n, &c)| self.x[n] * c).sum();
        }
    }

    /// UI state per part into `out`.
    pub fn states_into(&self, out: &mut Vec<f64>) {
        out.resize(self.devs.len(), 0.0);
        for (k, d) in self.devs.iter().enumerate() {
            out[k] = d.ui_state(&self.x);
        }
    }

    pub fn node_v(&self) -> Vec<f64> {
        self.x[..self.nnodes].to_vec()
    }

    /// Jacobian at the accepted solution: (G, C) value arrays for AC.
    pub fn linearize(&mut self) -> Result<(Vec<f64>, Vec<f64>), Diag> {
        Ok(self.linearize_only(None))
    }

    /// Device `k`'s share of [`Engine::linearize`] (its G and C entries at the operating point, no gmin shunts): the
    /// small-signal current through one part in an AC analysis (a diode's or LED's dynamic conductance and junction
    /// capacitance, which the node voltages alone do not give).
    pub fn linearize_device(&mut self, k: usize) -> (Vec<f64>, Vec<f64>) {
        self.linearize_only(Some(k))
    }

    /// Device `k`'s load alone at the accepted solution: its matrix stamp and its right-hand side, this part's share of
    /// the small-signal matrix and its source term (the `.sens` analysis differentiates the pair). Same mode as
    /// [`Engine::linearize`] (a transient load at h = infinity: capacitors open, inductors short), so `g` is the part's
    /// share of the AC / noise / pole-zero matrix; the gmin shunts are not included.
    pub(crate) fn device_load(&mut self, k: usize) -> (Vec<f64>, Vec<f64>) {
        let x = self.x.clone();
        self.xg.copy_from_slice(&x);
        let saved = self.st.clone();
        self.st.freeze();
        self.load_at_only(Mode::Tran, f64::INFINITY, Some(k));
        self.st = saved;
        (self.vals.clone(), self.rhs.clone())
    }

    /// G and C of every device, or of device `only`. C comes from the difference of two loads, so an entry that holds
    /// a large G keeps only the top bits of its C at h = 1: 1 pF next to a 1 uohm jumper (1e6 S) rounds to nothing, which
    /// put a test fixture 3 % off ngspice at 16 MHz. So load a third time at a fs step, where C/h dominates, and
    /// take that C wherever the two differ by no more than the round-off of the h = 1 one. A device whose load is not
    /// G + C/h (a behavioural block that filters over h) differs by more and keeps its h = 1 value.
    fn linearize_only(&mut self, only: Option<usize>) -> (Vec<f64>, Vec<f64>) {
        const H_FINE: f64 = 1e-15;
        let x = self.x.clone();
        self.xg.copy_from_slice(&x);
        let saved = self.st.clone();
        // G: transient-mode load with ag0 = 0 (h = inf): caps open, inductors
        // short, initial conditions inactive
        self.st.freeze();
        self.load_at_only(Mode::Tran, f64::INFINITY, only);
        let g = self.vals.clone();
        self.st.freeze();
        self.load_at_only(Mode::Tran, H_FINE, only);
        let gf = self.vals.clone();
        // G + C: BE load with ag0 = 1 (h = 1) and history at x
        self.st.freeze();
        self.load_at_only(Mode::Tran, 1.0, only);
        let gc = &self.vals;
        let c: Vec<f64> = (0..g.len())
            .map(|k| {
                let c1 = gc[k] - g[k];
                let cf = (gf[k] - g[k]) * H_FINE;
                if (cf - c1).abs() <= 8.0 * f64::EPSILON * (g[k].abs() + gc[k].abs()) {
                    cf
                } else {
                    c1
                }
            })
            .collect();
        self.st = saved;
        (g, c)
    }

    /// `load_at` of every device, or of device `only` alone (then without the gmin shunts).
    fn load_at_only(&mut self, mode: Mode, h: f64, only: Option<usize>) {
        self.vals.iter_mut().for_each(|v| *v = 0.0);
        self.rhs.iter_mut().for_each(|v| *v = 0.0);
        let mut cx = LoadCtx {
            x: &self.xg,
            m: crate::par::Stamps::direct(&mut self.vals),
            rhs: crate::par::Stamps::direct(&mut self.rhs),
            st: crate::par::StView::of(&mut self.st),
            mode,
            t: self.t,
            h,
            ag0: if mode == Mode::Dc { 0.0 } else { 1.0 / h },
            trap: false,
            gear: [0.0, 0.0],
            srcfact: 1.0,
            gmin: self.opts.gmin,
            fine_fd: self.opts.patient,
            noncon: false,
            init: false,
            pred: false,
            uic: false,
            max_step: self.max_step,
        };
        for (i, d) in self.devs.iter_mut().enumerate() {
            if only.is_none_or(|k| k == i) {
                d.load(&mut cx);
            }
        }
        if only.is_none() {
            for &hh in &self.weak_h {
                self.vals[hh] += self.opts.gmin;
            }
        }
        self.vals[0] = 0.0;
    }

    /// Restart integration order (after an in-place parameter change).
    pub fn reset_order(&mut self) {
        self.lu_key = None;
        self.order1 = true;
        self.npts = 0;
    }

    /// After a part's value changed while running (`Live::set_param`, a document edit), the integration starts again as a
    /// transient does from its starting point (`start_tran`): order 1 and the first step min(tstep / 10, 0.1 gap to the
    /// next breakpoint) / 10, from which the truncation control grows it again. The history before the edit says nothing
    /// about the new circuit, so with `reset_order` alone the next step was the full step at order 1 with no truncation
    /// check: an RC whose time constant became 10 steps was 1 % off a fresh Simulate from the same state (D46).
    pub fn restart_step(&mut self) {
        self.reset_order();
        let ms = self.effective_max();
        let tstep = if ms.is_finite() { ms } else { 1e-6 };
        let nb = self.next_breakpoint();
        let gap = if nb.is_finite() { nb - self.t } else { f64::INFINITY };
        let delta = (tstep / 10.0).min(0.1 * gap) / 10.0;
        self.h = self.h.min(delta).max(self.delmin);
    }

    /// Time `n` refactorizations + solves of the present matrix (dev profiling).
    pub fn bench_lu(&mut self, n: usize) -> (u32, usize) {
        for _ in 0..n {
            let _ = self.lu.factor(&self.vals);
            self.lu.solve(&mut self.rhs);
        }
        (self.lu.reorders(), self.lu.lu_nnz())
    }

    /// Sparse re-orderings so far (performance diagnostics).
    pub fn lu_reorders(&self) -> u32 {
        self.lu.reorders()
    }

    pub fn pattern(&self) -> &Pattern {
        &self.pat
    }
}

fn part_ref(p: &crate::circuit::Part) -> PartRef {
    // a type with a fixed pin list names its pins from the static table (no String per pin on a large deck); a type whose
    // pins depend on parameters builds them as before
    let pin_names = if crate::params::dynamic_pins(&p.kind) {
        PinNames::Owned((0..p.nets.len()).map(|k| crate::params::pin_name_of(p, k)).collect())
    } else {
        match crate::params::pin_names(&p.kind, p.variant.as_deref()) {
            Some(t) => PinNames::Static(t),
            None => PinNames::Owned((0..p.nets.len()).map(|k| crate::params::pin_name_of(p, k)).collect()),
        }
    };
    PartRef {
        id: p.id.clone(),
        kind: p.kind.clone(),
        pin_names,
        vlike: matches!(p.kind.as_str(), "vdc" | "vsin" | "vpulse" | "vpwl" | "vfunc" | "vsquare" | "vcvs" | "ind" | "wireseg" | "jumper" | "net_tie")
            || (p.kind == "battery" && p.num("r", 0.05) <= 1e-3)
            || (matches!(p.kind.as_str(), "res" | "fuse") && p.num("r", 1000.0) <= 1e-3),
        nets: p.nets.clone(),
        pins: p.pins.clone(),
        iso: p.kind == "gnd" && p.has("_iso"),
    }
}

/// Nets with no DC path to ground through conductive elements (they get a
/// gmin shunt so the matrix stays regular; the pre-checks report them).
fn weak_nets(c: &Circuit) -> Vec<usize> {
    use crate::checks::{dc_info, GND};
    let nn = c.nets.len();
    let mut parent: Vec<usize> = (0..nn).collect();
    fn find(p: &mut [usize], mut k: usize) -> usize {
        while p[k] != k {
            p[k] = p[p[k]];
            k = p[k];
        }
        k
    }
    for p in &c.parts {
        for gr in dc_info(p).groups {
            let nets: Vec<usize> = gr.iter().map(|&k| if k == GND { 0 } else { p.nets[k] }).collect();
            for w in nets.windows(2) {
                let (a, b) = (find(&mut parent, w[0]), find(&mut parent, w[1]));
                if a != b {
                    parent[a.max(b)] = a.min(b);
                }
            }
        }
    }
    let r0 = find(&mut parent, 0);
    (1..nn).filter(|&n| find(&mut parent, n) != r0).collect()
}

#[cfg(test)]
mod jump_tests {
    use super::*;

    /// The jump step (see `step`) is the full step, cut to the next breakpoint when that lies within it.
    #[test]
    fn jump_step_is_cut_to_the_next_breakpoint() {
        let c = crate::load(r#"{"bsc":1,"parts":[{"id":"V1","type":"vdc","pins":[[0,0],[0,4]],"p":{"v":1}},{"id":"R1","type":"res","pins":[[0,0],[0,4]],"p":{"r":1000}},{"id":"G","type":"gnd","pins":[[0,4]]}],"wires":[],"labels":[]}"#).unwrap();
        let mut e = Engine::new(&c).unwrap();
        e.t = 0.035;
        let hf = 1e-5;
        assert_eq!(e.jump_step(hf, 0.035 + 4e-6), (0.035 + 4e-6 - 0.035, true), "a breakpoint inside the step cuts it");
        assert_eq!(e.jump_step(hf, 0.035 + hf), (0.035 + hf - 0.035, true), "a breakpoint at the end of the step lands on it");
        assert_eq!(e.jump_step(hf, 0.035 + 2e-5), (hf, false), "a breakpoint beyond the step leaves it");
        assert_eq!(e.jump_step(hf, f64::INFINITY), (hf, false), "no breakpoint, no cut");
    }
}

#[cfg(test)]
mod accept_tests {
    use super::*;

    /// An inverter (`gate`, 74HC style: its output changes are `Edge` ramps) driven by a slow sine and loaded by an RC.
    /// Its discrete changes are the input-level changes and the scheduled output changes of `Chip::accept`.
    const DIGITAL_RC: &str = r#"{"bsc":1,"name":"digital-rc","parts":[{"id":"V1","type":"vsin","pins":[[0,0],[0,4]],"p":{"amp":2.0,"freq":100000,"offset":2.0}},{"id":"G1","type":"gnd","pins":[[0,4]]},{"id":"U1","type":"gate","variant":"inv","pins":[[0,0],[8,0]],"p":{"vcc":5}},{"id":"R1","type":"res","pins":[[8,0],[8,4]],"p":{"r":2000}},{"id":"C1","type":"cap","pins":[[8,0],[8,4]],"p":{"c":1e-9}},{"id":"G2","type":"gnd","pins":[[8,4]]}],"wires":[],"labels":[]}"#;

    /// A smooth digital change (a `Chip` accept, whose output transitions are `Edge` ramps) must not reset the
    /// integration history: the solution and its derivative are continuous across it, so order 2 resumes at once. On
    /// the old code every accept change set `npts = 0` and forced three backward-Euler steps (B7: 14 BE steps a cycle
    /// at 1.25 ns, which damped the Pierce oscillation).
    #[test]
    fn smooth_digital_changes_keep_the_integration_history() {
        let c = crate::load(DIGITAL_RC).unwrap();
        let mut e = Engine::new(&c).unwrap();
        e.op().unwrap();
        e.start_tran_until(2e-9, 20e-6);
        let (mut steps, mut resets) = (0u32, 0u32);
        while e.t < 18e-6 {
            e.step().expect("transient step");
            steps += 1;
            // `npts` is cleared only by a discrete change that restarts the integration (and by `start_tran`)
            if e.t > 3e-6 && e.npts == 0 {
                resets += 1;
            }
        }
        assert!(e.digital_log.len() >= 2, "the inverter never switched ({} digital changes), so no accept change was exercised", e.digital_log.len());
        assert_eq!(
            resets, 0,
            "a smooth digital change reset the integration history {resets} times in {steps} steps; the gate's output is an Edge ramp (C1), so the solution is continuous across it and the order must be kept"
        );
    }

    /// A fuse blowing is a real discontinuity: its conductance jumps from 100 S to 1 nS. The engine must still restart
    /// the integration there - the smooth accept reporting must not have removed the restart for hard changes.
    const FUSE_BLOW: &str = r#"{"bsc":1,"name":"fuse-blow","parts":[{"id":"V1","type":"vsin","pins":[[0,0],[0,4]],"p":{"amp":10.0,"freq":100000}},{"id":"G1","type":"gnd","pins":[[0,4]]},{"id":"F1","type":"fuse","pins":[[0,0],[8,0]],"p":{"r":0.01,"itrip":0.5}},{"id":"R1","type":"res","pins":[[8,0],[8,4]],"p":{"r":10}},{"id":"G2","type":"gnd","pins":[[8,4]]}],"wires":[],"labels":[]}"#;

    #[test]
    fn a_hard_change_still_restarts_the_integration() {
        let c = crate::load(FUSE_BLOW).unwrap();
        let mut e = Engine::new(&c).unwrap();
        e.op().unwrap();
        e.start_tran_until(2e-9, 5e-6);
        let mut resets = 0u32;
        while e.t < 5e-6 {
            e.step().expect("transient step");
            if e.npts == 0 {
                resets += 1;
            }
        }
        assert!(e.diags.iter().any(|d| d.message.contains("blew")), "the fuse did not blow, so no hard change was exercised");
        assert!(resets > 0, "the fuse blew but no accepted step restarted the integration");
    }
}
