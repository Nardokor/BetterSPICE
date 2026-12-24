//! Loss model: a MOSFET, IGBT or diode as an ideal switch whose losses come from the datasheet's headline figures.
//!
//! `loss_model` = 1 on an `nmos`, `pmos`, `igbt` or `diode` (not a Zener, TVS or varactor, which work in breakdown)
//! replaces the analog model by the switch below. Without it this file is never reached, so every other result stays
//! bit for bit as it was.
//!
//! # The switch
//!
//! * MOSFET channel: `1 / lm_ron` in both directions while the gate is on.
//! * IGBT: a knee, `v = V0 + rd i` with `V0 = lm_vce - rd lm_itest`, forward only. A freewheel diode with `fwd` = 1.
//! * Diode, body diode, freewheel diode: the same knee through `lm_vf` at `lm_itest`.
//! * The gate is on above the threshold (`vto` or `vth`) and off 10 % below it; the instant is an event of the time loop.
//! * Everything open leaks 1 nS. `bv` clamps the blocking voltage when it is set.
//!
//! # The losses
//!
//! Conduction: `e_cond` is the integral of v i over the accepted steps (trapezoid).
//!
//! Switching: every event adds the datasheet energy scaled with the current and the voltage it really switched,
//!
//! `E = E_test (I / I_test) (V / V_test)`
//!
//! the energy of the textbook hard-switched transition, a triangle of height V I over the crossover time (Mohan, Undeland
//! and Robbins, Power Electronics, 3rd ed., chapter 2: P = V I (tc,on + tc,off) f / 2). The datasheet defines Eon and Eoff
//! as the energy per pulse at one current and voltage (Infineon AN2011-05, "Dynamic behavior"). Measured parts bend away
//! from the straight line: SEMIKRON AN 1403 eq. 4 gives E ~ I^Ki V^Kv with Ki 1 and Kv 1.2 to 1.4 for an IGBT and Ki 0.5 to
//! 0.6 and Kv 0.6 for a freewheel diode. So take the figures near the working point: at half the current the straight line
//! gives half the recovery energy, SEMIKRON's exponent 0.66 to 0.71 of it.
//! With the datasheet's own I and V it gives the datasheet's own energy, and a converter's switching loss is
//! `(Eon + Eoff + Err) f`.
//!
//! The figures belong to a transition of finite length, the ideal switch has none. So each event looks at the circuit
//! over the time the overlap takes, `tw = 2 E_test / (V_test I_test)` (a triangle of height V I and energy E):
//!
//! | event | voltage | current |
//! |---|---|---|
//! | turn-on (`lm_eon`) | blocking voltage at the gate edge t0 | drain current at t0 + tw |
//! | turn-off (`lm_eoff`) | blocking voltage at t0 + tw | drain current at the gate edge t0 |
//! | recovery (`lm_err`) | reverse voltage at t0 + tw | largest diode current in t0 - tw .. t0 |
//!
//! t0 of a recovery is where the diode's voltage turns negative. Consequences that need no rule of their own: a
//! synchronous switch turned on while its body diode conducts loses nothing (V <= 0); a current that runs backwards
//! through the channel costs no turn-off (I <= 0); a diode whose current had already died away has no recovery (DCM).
//! `lm_eon` is the switch's own loss and `lm_err` the diode's own, so the commutation of one leg is counted once.
//! A datasheet `Eon` measured with the diode's recovery already contains the extra current in the switch, not the
//! diode's own `Err`.
//!
//! Not in the figures: the charge of a capacitor drawn across the switch, and a diode's forward recovery.
//!
//! # Readouts
//!
//! `p_loss` = `p_cond` + `p_sw` (W, over the last switching period), `e_on`, `e_off`, `e_rr` (J, the last event),
//! `e_cond`, `e_sw` (J, totals since the start) and `tj` (deg C) with a thermal resistance (`selfheat` keys).

use crate::circuit::Part;
use crate::diag::{codes, Diag};
use crate::device::{Device, Vccs, G2};
use crate::engine::{AcceptCtx, LoadCtx, Setup, States, EVENT_TOL};
use crate::math::CrMath as _;
use std::collections::VecDeque;

/// Leakage of everything that is open (S).
pub const GOFF: f64 = 1e-9;
/// Width of a knee's corner (V): i = (w / r) ln(1 + exp((v - V0) / w)).
pub const KNEE_W: f64 = 5e-3;
/// Slope of a knee without `lm_rd`, as a share of the drop: nearly constant voltage, as a single headline figure says.
const SLOPE: f64 = 0.02;
/// A diode counts as conducting above this share of the test current.
const COND_MIN: f64 = 1e-6;
/// Gate flips closer together than this (s) in a row that mean the source follows the gate.
const CHATTER: u32 = 60;

/// The part kinds with a loss model.
pub fn applies(kind: &str, variant: Option<&str>) -> bool {
    match kind {
        "nmos" | "pmos" | "igbt" => true,
        "diode" => !matches!(variant, Some("zener" | "tvs" | "tvs_bi" | "varactor")),
        _ => false,
    }
}

/// Does this part run as a loss model?
pub fn wants(p: &Part) -> bool {
    applies(&p.kind, p.variant.as_deref()) && p.num("loss_model", 0.0) != 0.0
}

/// [`wants`] on a part of the file, before it is netlisted.
pub fn wants_def(p: &crate::circuit::PartDef) -> bool {
    use serde_json::Value;
    applies(&p.kind, p.variant.as_deref())
        && match p.p.get("loss_model") {
            Some(Value::Number(n)) => n.as_f64() != Some(0.0),
            Some(Value::Bool(b)) => *b,
            Some(Value::String(s)) => crate::params::part_value(&p.kind, "loss_model", s).is_some_and(|v| v.is_finite() && v != 0.0),
            _ => false,
        }
}

/// The datasheet figures a loss model works with (`figures`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Figures {
    /// MOSFET on resistance (ohm).
    pub ron: f64,
    /// IGBT saturation voltage at `itest` (V).
    pub vce: f64,
    /// Slope resistance of the IGBT, or of a diode part (ohm).
    pub rd: f64,
    /// Forward voltage of the diode, body diode or freewheel diode at `itest` (V).
    pub vf: f64,
    pub eon: f64,
    pub eoff: f64,
    pub err: f64,
    pub itest: f64,
    pub vtest: f64,
}

/// Typical figures of a class (ron, vce, vf, eon, eoff, err, itest, vtest): one datasheet each, the parts the placed
/// analog models are fitted to. Where a datasheet gives rise and fall times or a recovery charge instead of energies:
/// E = V I t / 2, Err = Qrr V / 2. Mirrored by ui/src/engine/lossModel.ts (a test compares the two).
fn typical(kind: &str, variant: Option<&str>) -> [f64; 8] {
    match (kind, variant.unwrap_or("")) {
        // C3M0060065D: 60 mohm, 13.2 A, 400 V, body diode about 5 V, Qrr 62 nC
        ("nmos", "sic") => [0.06, 0.0, 4.8, 60e-6, 20e-6, 12e-6, 13.2, 400.0],
        // EPC2045: 7 mohm, 16 A, 50 V, reverse conduction 1.7 V, no recovery
        ("nmos", "gan") => [7e-3, 0.0, 1.7, 1.5e-6, 0.6e-6, 0.0, 16.0, 50.0],
        // IRLZ44N: 25 mohm at 5 V, 25 A, 28 V, tr 84 ns, tf 15 ns, Qrr 210 nC
        ("nmos", "power") => [0.025, 0.0, 1.3, 29e-6, 5.3e-6, 2.9e-6, 25.0, 28.0],
        // IRF5305: 60 mohm, 16 A, 28 V, tr 66 ns, tf 63 ns, Qrr 170 nC
        ("pmos", "power" | "gan" | "sic") => [0.06, 0.0, 1.3, 15e-6, 14e-6, 2.4e-6, 16.0, 28.0],
        // small signal, about 10 ns edges
        ("nmos", _) => [2.0, 0.0, 0.9, 30e-9, 30e-9, 30e-9, 0.2, 30.0],
        ("pmos", _) => [5.0, 0.0, 0.9, 20e-9, 20e-9, 20e-9, 0.13, 30.0],
        // IKW20N60T: 1.5 V, 20 A, 400 V, diode 1.65 V with Qrr 0.31 uC
        ("igbt", _) => [0.0, 1.5, 1.65, 0.31e-3, 0.46e-3, 60e-6, 20.0, 400.0],
        // 1N5819: no recovery
        ("diode", "schottky") => [0.0, 0.0, 0.45, 0.0, 0.0, 0.0, 1.0, 20.0],
        // 1N4148: trr 4 ns
        ("diode", "signal" | "switching") => [0.0, 0.0, 1.0, 0.0, 0.0, 0.2e-9, 0.01, 20.0],
        // UF4007 class: trr about 100 ns
        ("diode", "fast") => [0.0, 0.0, 1.2, 0.0, 0.0, 10e-6, 1.0, 400.0],
        // 1N4007 class: trr about 2 us
        _ => [0.0, 0.0, 1.0, 0.0, 0.0, 0.2e-3, 1.0, 400.0],
    }
}

/// The figures of a part: its `lm_*` keys, else the datasheet keys it already carries (`rdson`, `vce_sat`, `vf`), else
/// the class. An energy left empty moves with the test point the part gives, so it stays the same switching time.
pub fn figures(p: &Part) -> Figures {
    let t = typical(&p.kind, p.variant.as_deref());
    let pos = |keys: &[&str], d: f64| {
        let mut v = d;
        for k in keys.iter().rev() {
            let x = p.num(k, f64::NAN);
            if x.is_finite() && x > 0.0 {
                v = x;
            }
        }
        v
    };
    let itest = pos(&["lm_itest"], t[6]);
    let vtest = pos(&["lm_vtest"], t[7]);
    let k = (itest / t[6]) * (vtest / t[7]);
    let vce = if p.kind == "igbt" { pos(&["lm_vce", "vce_sat"], t[1]) } else { t[1] };
    let vf = match p.kind.as_str() {
        "igbt" => pos(&["lm_vf", "fwd_vf"], t[2]),
        "diode" => pos(&["lm_vf", "vf"], t[2]),
        _ => pos(&["lm_vf"], t[2]),
    };
    let ron = if t[0] > 0.0 { pos(&["lm_ron", "rdson", "rds_on"], t[0]) } else { 0.0 };
    let drop = if p.kind == "igbt" { vce } else { vf };
    Figures {
        ron,
        vce,
        rd: p.num("lm_rd", SLOPE * drop / itest).max(0.0),
        vf,
        eon: p.num("lm_eon", t[3] * k).max(0.0),
        eoff: p.num("lm_eoff", t[4] * k).max(0.0),
        err: p.num("lm_err", t[5] * k).max(0.0),
        itest,
        vtest,
    }
}

/// A slope resistance that would take more than the whole drop at the test current.
pub fn problem(p: &Part) -> Option<Diag> {
    if !wants(p) || !matches!(p.kind.as_str(), "igbt" | "diode") {
        return None;
    }
    let f = figures(p);
    let drop = if p.kind == "igbt" { f.vce } else { f.vf };
    (f.rd * f.itest > drop * (1.0 + 1e-9)).then(|| {
        Diag::error(
            codes::E_PARAM,
            format!("{}: the slope resistance drops more than {} at the test current.", p.id, crate::diag::eng(drop, "V")),
            format!("Set lm_rd of {} below {}.", p.id, crate::diag::eng(drop / f.itest, "Ω")),
        )
        .with_parts([p.id.clone()])
        .with_at(p.pins.first().copied())
    })
}

/// i = (w / r) ln(1 + exp((v - v0) / w)): zero below the knee, a line of slope 1 / r above it, through (vf, itest).
#[derive(Clone, Copy, Debug)]
pub struct Knee {
    pub v0: f64,
    pub g: f64,
}

impl Knee {
    fn through(v: f64, i: f64, r: f64) -> Knee {
        // a slope of 0 is a voltage source in all but name: 1 uV at the test current keeps the matrix regular
        let r = r.max(1e-6 / i);
        let y = r * i / KNEE_W;
        // softplus(u) = y  ->  u = ln(exp(y) - 1)
        let u = if y > 40.0 { y } else { (y.cr_exp() - 1.0).cr_ln() };
        Knee { v0: v - KNEE_W * u, g: 1.0 / r }
    }
    fn i(&self, v: f64) -> (f64, f64) {
        let u = (v - self.v0) / KNEE_W;
        if u > 40.0 {
            (self.g * KNEE_W * u, self.g)
        } else if u < -700.0 {
            (0.0, 0.0)
        } else {
            let e = u.cr_exp();
            (self.g * KNEE_W * e.cr_ln_1p(), self.g * e / (1.0 + e))
        }
    }
}

/// What the part is electrically, in the coordinates of an N-channel part (`pol` = -1 flips every voltage and current).
#[derive(Clone, Debug)]
pub struct Model {
    pub fig: Figures,
    pub pol: f64,
    /// Gate thresholds: on above `von`, off below `voff`. None: a plain diode.
    pub gate: Option<(f64, f64)>,
    /// Forward knee of an IGBT. None: a channel of `1 / ron`.
    pub fwd: Option<Knee>,
    /// The diode from source to drain.
    pub rev: Option<Knee>,
    /// Breakdown of the blocking direction.
    pub bv: Option<Knee>,
    /// (Rth K/W, Cth J/K, ambient deg C)
    pub heat: Option<(f64, f64, f64)>,
}

/// Gate thresholds (von, voff) of a controlled part in N-channel coordinates.
pub fn thresholds(p: &Part) -> (f64, f64) {
    let pol = if p.kind == "pmos" { -1.0 } else { 1.0 };
    let v = if p.kind == "igbt" {
        p.num("vth", 5.0)
    } else {
        let d = pol * if super::semi::is_vdmos(p) { 3.0 } else { 2.0 };
        let mut v = d;
        for k in ["vth0", "vt0", "vto"] {
            v = p.num(k, v);
        }
        if p.variant.as_deref() == Some("dep") {
            v = -pol * v.abs();
        }
        pol * v
    };
    (v, v - (0.1 * v.abs()).max(0.05))
}

impl Model {
    pub fn new(p: &Part) -> Model {
        let fig = figures(p);
        let own = SLOPE * fig.vf / fig.itest;
        let diode = |r: f64| Knee::through(fig.vf, fig.itest, r);
        let bv = p.num("bv", 0.0).abs();
        let slope = if fig.ron > 0.0 { fig.ron } else { SLOPE * bv.max(1.0) / fig.itest };
        Model {
            fig,
            pol: if p.kind == "pmos" { -1.0 } else { 1.0 },
            gate: (p.kind != "diode").then(|| thresholds(p)),
            fwd: (p.kind == "igbt").then(|| Knee::through(fig.vce, fig.itest, fig.rd)),
            rev: match p.kind.as_str() {
                "diode" => Some(diode(fig.rd)),
                "igbt" => (p.num("fwd", 0.0) != 0.0).then(|| diode(own)),
                _ => Some(diode(own)),
            },
            bv: (bv > 0.0 && bv < 1e30).then(|| Knee { v0: bv, g: 1.0 / slope }),
            heat: super::selfheat::thermal(p),
        }
    }
    /// The channel fully on: (i, di/dv) at `v`.
    fn channel(&self, v: f64) -> (f64, f64) {
        match &self.fwd {
            Some(k) => k.i(v),
            None => (v / self.fig.ron, 1.0 / self.fig.ron),
        }
    }
    /// The diode's own current, source to drain.
    fn diode(&self, v: f64) -> f64 {
        self.rev.map_or(0.0, |k| k.i(-v).0)
    }
    /// Drain current and conductance at `v` with the channel at share `m`.
    fn drain(&self, v: f64, m: f64) -> (f64, f64) {
        let (mut i, mut g) = (GOFF * v, GOFF);
        if m > 0.0 {
            let (ic, gc) = self.channel(v);
            i += m * ic;
            g += m * gc;
        }
        if let Some(k) = &self.rev {
            let (id, gd) = k.i(-v);
            i -= id;
            g += gd;
        }
        if let Some(k) = &self.bv {
            let (ib, gb) = k.i(v);
            i += ib;
            g += gb;
        }
        (i, g)
    }
    /// The channel's share in an operating point: ln(m) moves along a smoothstep between the two thresholds, so the
    /// Newton iteration has a slope to follow. It runs from 0 to 1 exactly: the leak of the open switch is `drain`'s own, and a
    /// share that ended at GOFF ron added the same nanosiemens again (96 nA instead of 48 nA at 48 V). (m, dm/dvgs)
    fn share(&self, vgs: f64) -> (f64, f64) {
        let Some((von, voff)) = self.gate else { return (0.0, 0.0) };
        let u = ((vgs - voff) / (von - voff)).clamp(0.0, 1.0);
        let ln_off = (GOFF * self.fig.ron.max(1e-6)).cr_ln();
        let e = ((1.0 - u * u * (3.0 - 2.0 * u)) * ln_off).cr_exp();
        let off = ln_off.cr_exp();
        ((e - off) / (1.0 - off), -e / (1.0 - off) * ln_off * 6.0 * u * (1.0 - u) / (von - voff))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Ev {
    On,
    Off,
    Rr,
}

/// A switching event whose second quantity is still to come at `at`.
#[derive(Clone, Copy, Debug)]
struct Pending {
    ev: Ev,
    /// The voltage (turn-on) or the current (turn-off, recovery) already known.
    known: f64,
    at: f64,
    /// Points seen since the event.
    n: u32,
}

#[derive(Clone, Copy, Debug, Default)]
struct Sample {
    t: f64,
    v: f64,
    i: f64,
}

/// Everything that moves: the switch state and the running sums (a live edit hands it on whole).
#[derive(Clone, Debug)]
struct Run {
    /// No accepted point yet: the switch state is not known, the load is the smooth one.
    fresh: bool,
    /// The last accepted point was an operating point.
    dc: bool,
    on: bool,
    cond: bool,
    /// The gate flipped at the last accepted point: the power of the next step is the new state's.
    flipped: bool,
    /// The channel's share the last accepted point was solved with. Its currents belong to this one, also when the gate
    /// flipped there: the new state's channel at the old state's voltage would show V / Ron, a current that never flowed.
    m: f64,
    last: Sample,
    p: f64,
    hist: VecDeque<(f64, f64)>,
    wait: Vec<Pending>,
    e_cond: f64,
    e_sw: f64,
    e_last: [f64; 3],
    /// Where the averages start, the last period mark, and the last full period (length, conduction W, switching W).
    start: (f64, f64, f64),
    mark: Option<(f64, f64, f64)>,
    period: Option<(f64, f64, f64)>,
    gate_marks: bool,
    tj: f64,
    t_flip: f64,
    chatter: u32,
}

impl Run {
    fn new(ta: f64) -> Run {
        Run {
            fresh: true,
            dc: false,
            on: false,
            cond: false,
            flipped: false,
            m: 0.0,
            last: Sample::default(),
            p: 0.0,
            hist: VecDeque::new(),
            wait: Vec::new(),
            e_cond: 0.0,
            e_sw: 0.0,
            e_last: [0.0; 3],
            start: (0.0, 0.0, 0.0),
            mark: None,
            period: None,
            gate_marks: false,
            tj: ta,
            t_flip: f64::NEG_INFINITY,
            chatter: 0,
        }
    }
    /// A switching period ends and the next begins.
    fn mark(&mut self, t: f64) {
        if let Some((t0, c0, s0)) = self.mark {
            if t > t0 {
                self.period = Some((t - t0, (self.e_cond - c0) / (t - t0), (self.e_sw - s0) / (t - t0)));
            }
        }
        self.mark = Some((t, self.e_cond, self.e_sw));
    }
    /// (conduction W, switching W): the last full period; past its length the time since it, before one the time since the start.
    fn average(&self) -> (f64, f64) {
        let t = self.last.t;
        let since = match (self.period, self.mark) {
            (Some((len, c, s)), Some(m)) => {
                if t - m.0 <= len * (1.0 + 1e-9) {
                    return (c, s);
                }
                m
            }
            _ => self.start,
        };
        if t > since.0 {
            ((self.e_cond - since.1) / (t - since.0), (self.e_sw - since.2) / (t - since.0))
        } else {
            (self.p, 0.0)
        }
    }
}

pub struct LossSwitch {
    id: String,
    kind: String,
    /// drain (collector, cathode), gate, source (emitter, anode)
    d: usize,
    g: usize,
    s: usize,
    bulk: Option<usize>,
    md: Model,
    main: G2,
    gm: Vccs,
    gs: G2,
    bs: G2,
    run: Run,
    diags: Vec<Diag>,
}

/// The device of a part with `wants(p)`.
pub fn build(p: &Part) -> Result<Box<dyn Device>, Diag> {
    if let Some(d) = problem(p) {
        return Err(d);
    }
    Ok(Box::new(LossSwitch::new(p)))
}

impl LossSwitch {
    pub fn new(p: &Part) -> LossSwitch {
        let md = Model::new(p);
        let (d, g, s) = if p.kind == "diode" { (p.nets[1], 0, p.nets[0]) } else { (p.nets[0], p.nets[1], p.nets[2]) };
        let run = Run::new(md.heat.map_or(27.0, |h| h.2));
        LossSwitch {
            id: p.id.clone(),
            kind: p.kind.clone(),
            d,
            g,
            s,
            bulk: (matches!(p.kind.as_str(), "nmos" | "pmos") && p.nets.len() > 3).then(|| p.nets[3]),
            md,
            main: G2::default(),
            gm: Vccs::default(),
            gs: G2::default(),
            bs: G2::default(),
            run,
            diags: vec![],
        }
    }
    fn v(&self, x: &[f64]) -> (f64, f64) {
        (self.md.pol * (x[self.d] - x[self.s]), self.md.pol * (x[self.g] - x[self.s]))
    }
    /// The channel's share at the last solution, with the gate at `vgs`.
    fn m(&self, vgs: f64) -> f64 {
        if self.run.dc || self.run.fresh {
            self.md.share(vgs).0
        } else {
            self.run.m
        }
    }
    fn mid(&self) -> f64 {
        self.md.gate.map_or(f64::INFINITY, |(a, b)| 0.5 * (a + b))
    }
    /// Would the gate at `vgs` flip the switch?
    fn flips(&self, vgs: f64) -> bool {
        match self.md.gate {
            Some((von, voff)) => {
                if self.run.on {
                    vgs < voff
                } else {
                    vgs > von
                }
            }
            None => false,
        }
    }
    fn book(&mut self, ev: Ev, v: f64, i: f64) {
        let f = &self.md.fig;
        let (k, e) = match ev {
            Ev::On => (0, f.eon),
            Ev::Off => (1, f.eoff),
            Ev::Rr => (2, f.err),
        };
        let e = e * (v.max(0.0) / f.vtest) * (i.max(0.0) / f.itest);
        self.run.e_last[k] = e;
        self.run.e_sw += e;
        if let Some((_, cth, _)) = self.md.heat {
            if cth > 0.0 {
                self.run.tj += e / cth;
            }
        }
    }
    fn window(&self, ev: Ev) -> f64 {
        let f = &self.md.fig;
        2.0 * match ev {
            Ev::On => f.eon,
            Ev::Off => f.eoff,
            Ev::Rr => f.err,
        } / (f.vtest * f.itest)
    }
    /// The events whose window has closed at sample `now` (all of them when the switch moves again: `cut`).
    fn settle(&mut self, now: Sample, cut: bool) {
        let last = self.run.last;
        let mut k = 0;
        while k < self.run.wait.len() {
            let w = self.run.wait[k];
            if !cut && now.t < w.at {
                self.run.wait[k].n += 1;
                k += 1;
                continue;
            }
            self.run.wait.remove(k);
            // the point at `at` between the last two samples; the sample of the event itself belongs to the old state
            let f = if cut || w.n == 0 || now.t <= last.t { 1.0 } else { ((w.at - last.t) / (now.t - last.t)).clamp(0.0, 1.0) };
            let (v, i) = (last.v + f * (now.v - last.v), last.i + f * (now.i - last.i));
            match w.ev {
                Ev::On => self.book(Ev::On, w.known, i),
                Ev::Off => self.book(Ev::Off, v, w.known),
                Ev::Rr => self.book(Ev::Rr, v, w.known),
            }
        }
    }
    /// Largest diode current between `a` and `b` (linear between points).
    fn peak(&self, a: f64, b: f64) -> f64 {
        let h = &self.run.hist;
        let mut m = 0.0f64;
        for k in 0..h.len() {
            let (t, i) = h[k];
            if t >= a && t <= b {
                m = m.max(i);
            }
            if k > 0 && h[k - 1].0 < a && t > a {
                let (t0, i0) = h[k - 1];
                m = m.max(i0 + (i - i0) * (a - t0) / (t - t0));
            }
        }
        m
    }
}

impl Device for LossSwitch {
    fn setup(&mut self, s: &mut Setup) {
        self.main = G2::new(s, self.d, self.s);
        if self.md.gate.is_some() {
            self.gm = Vccs::new(s, self.d, self.s, self.g, self.s);
            self.gs = G2::new(s, self.g, self.s);
        }
        if let Some(b) = self.bulk {
            self.bs = G2::new(s, b, self.s);
        }
    }

    fn load(&mut self, cx: &mut LoadCtx) {
        let (v, vgs) = self.v(cx.x);
        let pol = self.md.pol;
        let smooth = cx.dc() || self.run.fresh;
        let (m, dm) = if smooth { self.md.share(vgs) } else { (self.run.on as u8 as f64, 0.0) };
        let (i, g) = self.md.drain(v, m);
        self.main.conductance(cx, g);
        let mut ieq = i - g * v;
        if dm != 0.0 {
            let gm = dm * self.md.channel(v).0;
            self.gm.stamp(cx, gm);
            ieq -= gm * vgs;
        }
        self.main.current(cx, pol * ieq);
        if self.md.gate.is_some() {
            self.gs.conductance(cx, GOFF);
        }
        if self.bulk.is_some() {
            self.bs.conductance(cx, GOFF);
        }
    }

    fn event(&self, a: &AcceptCtx) -> bool {
        !a.dc && !self.run.fresh && self.flips(self.v(a.x).1)
    }

    fn accept(&mut self, a: &AcceptCtx) -> bool {
        let (v, vgs) = self.v(a.x);
        let imin = COND_MIN * self.md.fig.itest;
        if a.dc || a.uic || self.run.fresh {
            // the state of the start point, with nothing lost yet
            let ta = self.md.heat.map_or(27.0, |h| h.2);
            self.run = Run::new(ta);
            if a.dc {
                self.run.dc = true;
            }
            let m = self.m(vgs);
            let (i, _) = self.md.drain(v, m);
            let id = self.md.diode(v);
            let r = &mut self.run;
            r.m = m;
            r.fresh = false;
            r.start.0 = a.t;
            r.last = Sample { t: a.t, v, i };
            r.p = v * i;
            r.cond = id > imin;
            r.hist.push_back((a.t, id));
            if let (Some((rth, _, ta)), true) = (self.md.heat, a.dc) {
                r.tj = ta + rth * r.p.max(0.0);
            }
            self.run.on = vgs > self.mid();
            return false;
        }
        self.run.dc = false;
        self.run.m = self.run.on as u8 as f64;
        let (i, _) = self.md.drain(v, self.run.m);
        let id = self.md.diode(v);
        let now = Sample { t: a.t, v, i };
        let h = a.t - a.t_prev;
        let p = v * i;
        // conduction: the step after a flip runs at the new state's power, so no v of one state meets the i of the other
        let p0 = if self.run.flipped { p } else { self.run.p };
        let de = 0.5 * (p0 + p) * h;
        self.run.e_cond += de;
        if let Some((rth, cth, ta)) = self.md.heat {
            if cth > 0.0 && h > 0.0 {
                let ss = ta + rth * de / h;
                self.run.tj = ss + (self.run.tj - ss) * (-h / (rth * cth)).cr_exp();
            }
        }
        self.settle(now, false);
        // the diode
        let tw = self.window(Ev::Rr);
        let mut changed = false;
        if self.md.rev.is_some() {
            self.run.hist.push_back((a.t, id));
            if self.run.cond && v > 0.0 {
                self.run.cond = false;
                changed = true;
                let v0 = self.run.last.v;
                let t0 = if v0 < 0.0 { a.t_prev + h * (-v0) / (v - v0) } else { a.t_prev };
                if tw > 0.0 {
                    let known = self.peak(t0 - tw, t0);
                    if a.t >= t0 + tw {
                        self.book(Ev::Rr, v, known);
                    } else {
                        self.run.wait.push(Pending { ev: Ev::Rr, known, at: t0 + tw, n: 1 });
                    }
                }
            } else if !self.run.cond && id > imin {
                self.run.cond = true;
                changed = true;
                if !self.run.gate_marks {
                    self.run.mark(a.t);
                }
            }
            // keep one point before the window
            while self.run.hist.len() > 2 && self.run.hist[1].0 <= a.t - 1.01 * tw {
                self.run.hist.pop_front();
            }
        }
        // the gate
        let flip = self.flips(vgs);
        if flip {
            self.settle(now, true);
            self.run.on = !self.run.on;
            let ev = if self.run.on { Ev::On } else { Ev::Off };
            if self.run.on {
                if !self.run.gate_marks {
                    self.run.gate_marks = true;
                    self.run.mark = None;
                    self.run.period = None;
                }
                self.run.mark(a.t);
            }
            let tw = self.window(ev);
            if tw > 0.0 {
                self.run.wait.push(Pending { ev, known: if self.run.on { v } else { i }, at: a.t + tw, n: 0 });
            } else {
                self.run.e_last[if self.run.on { 0 } else { 1 }] = 0.0;
            }
            self.run.chatter = if a.t - self.run.t_flip < 4.0 * EVENT_TOL { self.run.chatter + 1 } else { 0 };
            self.run.t_flip = a.t;
            if self.run.chatter == CHATTER {
                self.diags.push(
                    Diag::warning(
                        "W_LOSS_GATE",
                        format!("{} switches on and off without end: its source follows its gate.", self.id),
                        format!("Drive the gate of {} from its source, or turn its loss model off.", self.id),
                    )
                    .with_parts([self.id.clone()])
                    .at_time(a.t),
                );
            }
        }
        let r = &mut self.run;
        r.flipped = flip;
        r.last = now;
        r.p = p;
        if let Some((rth, cth, ta)) = self.md.heat {
            if cth <= 0.0 {
                let (c, s) = r.average();
                r.tj = ta + rth * (c + s);
            }
        }
        changed || flip
    }

    fn pin_currents(&self, x: &[f64], _st: &States, out: &mut [f64]) {
        let (v, vgs) = self.v(x);
        let i = self.md.pol * self.md.drain(v, self.m(vgs)).0;
        if self.kind == "diode" {
            out[0] = -i;
            out[1] = i;
            return;
        }
        let ig = GOFF * (x[self.g] - x[self.s]);
        let ib = self.bulk.map_or(0.0, |b| GOFF * (x[b] - x[self.s]));
        out[0] = i;
        out[1] = ig;
        out[2] = -i - ig - ib;
        if self.bulk.is_some() {
            out[3] = ib;
        }
    }

    fn noise(&self, x: &[f64], out: &mut Vec<crate::noise::NoiseSrc>) {
        if self.md.fwd.is_none() && self.md.gate.is_some() {
            let g = self.m(self.v(x).1) / self.md.fig.ron;
            out.push(crate::noise::NoiseSrc::thermal("thermal", self.d, self.s, g, crate::noise::T_NOM));
        }
    }

    fn ui_state(&self, _x: &[f64]) -> f64 {
        self.run.on as u8 as f64
    }

    fn update(&mut self, p: &Part) -> Result<bool, Diag> {
        if !wants(p) {
            return Ok(false);
        }
        if let Some(d) = problem(p) {
            return Err(d);
        }
        let had = self.md.heat.is_some();
        self.md = Model::new(p);
        // a thermal resistance adds or removes the tj readout
        Ok(had == self.md.heat.is_some())
    }

    fn readouts(&self, _x: &[f64], out: &mut Vec<(&'static str, f64)>) {
        let r = &self.run;
        let (c, s) = r.average();
        out.push(("p_loss", c + s));
        out.push(("p_cond", c));
        out.push(("p_sw", s));
        if self.md.gate.is_some() {
            out.push(("e_on", r.e_last[0]));
            out.push(("e_off", r.e_last[1]));
        }
        if self.md.rev.is_some() {
            out.push(("e_rr", r.e_last[2]));
        }
        out.push(("e_cond", r.e_cond));
        out.push(("e_sw", r.e_sw));
        if self.md.heat.is_some() {
            out.push(("tj", r.tj));
        }
    }

    fn take_diags(&mut self) -> Vec<Diag> {
        std::mem::take(&mut self.diags)
    }

    fn take_state(&mut self) -> Option<Box<dyn std::any::Any>> {
        Some(Box::new(self.run.clone()))
    }

    fn give_state(&mut self, s: Box<dyn std::any::Any>) {
        if let Ok(r) = s.downcast::<Run>() {
            self.run = *r;
        }
    }
}
