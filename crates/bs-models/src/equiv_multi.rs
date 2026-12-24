//! Live-view equivalents of multi-pin vendor subcircuits (`bspice models equiv --family multi`), tier 2 of the plan that
//! `equiv.rs` started with the two-terminal parts. Three families, tried in this order for every subcircuit that has no
//! live-view fit:
//!
//! 1. **Power MOSFETs** (`mos`): pins named drain / gate / source (+ Kelvin source, sense, bulk, thermal pins Tj / Tcase,
//!    tied off in the rig). The vendor model is measured in ngspice (Id(Vgs) at Vds = 0.1 V, Id(Vds) at three gate
//!    voltages, Ciss / Crss / Coss from a small-signal AC run at a drain bias of 0.4 BV, the body diode from the reverse
//!    I-V) and an engine `nmos` / `pmos` (`power` variant: VTO, KP, LAMBDA, RD, CGS, CGD, CBD and the bulk junction IS as
//!    the body diode) is fitted to it by Levenberg-Marquardt on the level-1 equations. The error is the RMS of
//!    (Imodel - Ivendor) / (Ivendor + 3 % of the curve maximum) over all three Id curves; a fit above `MAX_MOS_RMS` is rejected.
//! 2. **Logic gates** (`logic`): a 1- or 2-input gate or buffer whose function the part name gives (74xx00 NAND, 02 NOR,
//!    04 inverter, 08 AND, 32 OR, 86 XOR, ...) and whose pins name A / B / Y (+ supply). It maps onto the engine's `not`,
//!    `and`, `or`, `nand`, `nor`, `xor` and only keeps the record when the vendor model's own truth table (measured in
//!    ngspice at the family's supply) agrees. The engine block has its own `vdd` and default timing.
//! 3. **Generic N-port** (`nport`): everything else. A passive loading model measured at the part's operating point: the
//!    supply current as a conductance from each supply pin to the ground pin, and the input conductance of every signal pin
//!    that is high-impedance (outputs are left open: a resistor on an output would load the circuit). No function: it
//!    keeps pins from being left open and rails from being unloaded, and says so (`W_LIVE_GENERIC`).
//!
//! Simulate keeps running the vendor model in every case. The record format is the one of `equiv.rs`:
//! `{equiv: {type, variant?, p, pins?}, err, max, band, how, detail?}`. `how` is the short sentence the live view
//! shows (at most 240 characters); [`HowText`] builds it from source, key figures, assumed figures and what is not
//! modelled, and `detail` keeps the full text (rows, limits, residuals, pin maps) where a family has one.

use crate::deck::Deck;
use crate::equiv::{EquivJob, EquivOut};
use crate::ng::{self, Mode, NgFail, Plot};
use crate::validate::{assemble, dut_lines};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::time::Duration;

/// Highest RMS relative current error of a MOSFET fit (floor: 3 % of the curve maximum) for the fit to be kept.
pub const MAX_MOS_RMS: f64 = 0.35;
/// Highest relative error of the on-resistance (Id at Vgs = the highest gate level, Vds = 0.1 V).
pub const MAX_RDS_ERR: f64 = 0.35;
/// Thermal voltage at ngspice's 300.15 K.
const VT: f64 = 0.025864186;
/// Nodes of a thermal pin are tied to 25 (the models count temperature in volts = degrees Celsius).
const T_AMB: f64 = 25.0;
/// Series resistance (ohms) between a signal pin's bias source and the pin in the N-port bench.
const SERIES_R: f64 = 100.0;
/// Highest input conductance of a signal pin that still counts as an input (below it: more than 10 kOhm).
const INPUT_G_MAX: f64 = 1e-4;

// ------------------------------------------------------------------------------------------------------ pin roles

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Drain,
    Gate,
    Source,
    /// Kelvin source, source sense: tied to the source.
    SourceAlias,
    Bulk,
    /// Tj, Tcase, Ttop ...: a temperature node, held at 25 (degrees as volts).
    Thermal,
    Ground,
    Supply,
    Other,
}

/// Role of a pin from its name (case-insensitive).
pub fn role(name: &str) -> Role {
    let u = name.trim().to_ascii_uppercase();
    let u = u.as_str();
    match u {
        "D" | "DRAIN" | "DRN" | "D1" => Role::Drain,
        "G" | "GATE" | "GT" | "G1" => Role::Gate,
        "S" | "SOURCE" | "SRC" | "S1" | "SOURCE1" => Role::Source,
        "SOURCE_K" | "SOURCE_SENSE" | "S2" | "KS" | "SK" | "SENSE" | "KELVIN" | "SOURCE_KELVIN" | "S_K" | "SS" | "SOURCE2" | "KSOURCE" | "SOURCEK" | "SRC2" => Role::SourceAlias,
        "B" | "BULK" | "SUB" | "BODY" => Role::Bulk,
        "TJ" | "TCASE" | "TC" | "TTOP" | "TBOTTOM" | "TAMB" | "TEMP" | "TH" | "TJ1" | "TJUNC" | "TCASE1" | "TB" => Role::Thermal,
        "GND" | "VSS" | "AGND" | "DGND" | "PGND" | "COM" | "GROUND" | "VGND" | "0" | "V-" | "VEE" | "GND1" | "GNDA" | "GNDD" | "SGND" | "LGND" => Role::Ground,
        "VCC" | "VDD" | "V+" | "VIN" | "VS" | "AVDD" | "DVDD" | "VCCA" | "VCCB" | "VPOS" | "VBAT" | "VP" | "+V" | "VDDA" | "VSUP" | "VCC1" | "VCC2" | "VDDIO" | "VPLUS" | "VPP" | "AVCC" | "DVCC" | "VBUS" | "V+IN" | "VCCIO" | "VDD1" | "VDD2" => Role::Supply,
        _ => Role::Other,
    }
}

// ------------------------------------------------------------------------------------------------------ rig

/// A multi-pin bench: the vendor deck, one node per subcircuit pin, and the mode it runs in.
pub struct PinRig<'a> {
    pub deck: &'a Deck,
    pub mode: Mode,
    pub model: String,
    /// node name of each subcircuit pin ("0" for a pin tied to ground)
    pub nodes: Vec<String>,
    pub timeout: Duration,
    pub dead: bool,
    /// global `.param`s some libraries expect the test bench to define (`vcc`, `speed` ...), found from "Undefined parameter"
    pub params: Vec<(String, f64)>,
    /// the retry of a part whose bench stopped ngspice: sweeps are slow ramps from the unpowered state, or start beside
    /// zero instead of on it (a vendor expression such as `tanh(x^(1/k))^k` has no slope there), and the breakdown sweep
    /// has a series resistor
    pub gentle: bool,
}

/// A guess for a global parameter a vendor library leaves to the bench: supplies at 5 V, `speed` 1, `pi`.
fn param_guess(name: &str) -> Option<f64> {
    let n = name.to_ascii_lowercase();
    if n == "pi" {
        return Some(std::f64::consts::PI);
    }
    if n == "speed" {
        return Some(1.0);
    }
    let supply = ["vcc", "vdd", "vsup", "supply", "vs", "vpwr"];
    supply.iter().any(|s| n == *s || (n.starts_with(s) && n[s.len()..].chars().all(|c| c.is_ascii_digit() || c == '_'))).then_some(5.0)
}

/// Names in ngspice's "Undefined parameter [x]" lines.
fn undefined_params(msg: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut rest = msg;
    while let Some(i) = rest.find("Undefined parameter [") {
        rest = &rest[i + "Undefined parameter [".len()..];
        if let Some(j) = rest.find(']') {
            let n = rest[..j].trim().to_ascii_lowercase();
            if !n.is_empty() && !out.contains(&n) {
                out.push(n);
            }
        }
    }
    out
}

thread_local! {
    static FIXED_STEPS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The benches of this thread solve a hard point with source steps of a fixed number ([`bench_options`]). The retry of a part sets it.
pub(crate) fn fixed_steps(on: bool) {
    FIXED_STEPS.with(|f| f.set(on));
}

thread_local! {
    static IN_JOB: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Run `f` with benches that end before the job does: one that could still run when the driver kills the worker is not started.
/// For a comparison after the part has its record, which would be lost with the worker.
fn inside_the_job<T>(f: impl FnOnce() -> T) -> T {
    let before = IN_JOB.with(|c| c.replace(true));
    let r = f();
    IN_JOB.with(|c| c.set(before));
    r
}

/// The option lines a bench runs with, the second after the first did not converge. ngspice's own source stepping adapts its step
/// and goes on for good at a point where the vendor model jumps (LMT70 at 0 V: 30 s and no end, 0.5 s with ten fixed steps), and
/// each of its tries is given up after `itl` iterations only. `fixed` takes ten steps and ngspice's own iteration limits, so a hard
/// point is solved or is a failure the caller can read: the bench from the ground pin and the held one come after that.
fn bench_options(fixed: bool) -> [&'static str; 2] {
    if fixed {
        [".options reltol=1e-3 srcsteps=10 itl1=100 itl2=50", ".options reltol=1e-3 srcsteps=10 abstol=1e-10 vntol=1e-5 gmin=1e-10 rshunt=1e12 itl1=100 itl2=50 method=gear"]
    } else {
        [".options reltol=1e-3 itl1=500 itl2=200", ".options reltol=1e-3 abstol=1e-10 vntol=1e-5 gmin=1e-10 rshunt=1e12 itl1=1000 itl2=500 method=gear"]
    }
}

impl PinRig<'_> {
    /// Run `ana` with the bench lines `src` around `XDUT <nodes> <model>`.
    pub fn run(&mut self, title: &str, src: &[String], ana: &str) -> Result<Plot, NgFail> {
        self.run_with(title, src, ana, true)
    }

    /// Run a bench of two copies, the vendor model and `src`'s own (`own`), as two decks: each finds its operating point alone. `src` gives the
    /// lines with the side they belong to: `p` the vendor model, `q` the other copy, else both.
    pub fn run_apart(&mut self, title: &str, src: &[(char, String)], ana: &str) -> Result<Plot, NgFail> {
        let side = |c: char| -> Vec<String> { src.iter().filter(|l| l.0 != c).map(|l| l.1.clone()).collect() };
        let mut p = self.run_with(title, &side('q'), ana, true)?;
        let q = self.run_with(title, &side('p'), ana, false)?;
        if q.x.len() != p.x.len() {
            return Err(nofail(&format!("{title}: the two copies gave a different number of points")));
        }
        for (k, v) in q.v {
            p.v.entry(k).or_insert(v);
        }
        for (k, v) in q.c {
            p.c.entry(k).or_insert(v);
        }
        Ok(p)
    }

    /// [`PinRig::run`] with both copies in one deck, and when that has no solution [`PinRig::run_apart`].
    pub fn run_pair(&mut self, title: &str, src: &[(char, String)], ana: &str) -> Result<Plot, NgFail> {
        let all: Vec<String> = src.iter().map(|l| l.1.clone()).collect();
        match self.run(title, &all, ana) {
            Err(e) if !e.fatal && !self.dead && e.kind == "run" => self.run_apart(title, src, ana).map_err(|f| if f.fatal { f } else { e }),
            r => r,
        }
    }

    fn run_with(&mut self, title: &str, src: &[String], ana: &str, dut: bool) -> Result<Plot, NgFail> {
        let mut last: Option<NgFail> = None;
        for _round in 0..3 {
            for opts in bench_options(FIXED_STEPS.with(|f| f.get())) {
                let mut lines = vec![opts.to_string()];
                lines.extend(self.params.iter().map(|(n, v)| format!(".param {n}={v}")));
                lines.extend(src.iter().cloned());
                if dut {
                    lines.extend(dut_lines(self.deck, &self.nodes, &self.model));
                }
                lines.push(ana.to_string());
                let a = assemble(self.deck, title, &lines);
                // the bench ngspice stops on or never ends
                if let Some(f) = std::env::var_os("BSPICE_EQUIV_DUMP") {
                    let _ = std::fs::write(f, a.lines.join("\n"));
                }
                // BSPICE_RIG_DUMP=<folder>: every bench deck as a file `bspice models ngrun` takes, the last one on top
                if let Some(d) = std::env::var_os("BSPICE_RIG_DUMP") {
                    let f = format!("{}-{}-{:?}.cir", self.model.replace(|c: char| !c.is_ascii_alphanumeric(), "_"), title.replace(' ', "_"), self.mode);
                    let _ = std::fs::write(std::path::Path::new(&d).join(f), a.lines.join("\n"));
                }
                if IN_JOB.with(|c| c.get()) && !ng::job_has_room(self.timeout) {
                    return Err(nofail(&format!("{title}: no time left in this job")));
                }
                match ng::run(&a.lines, self.mode, self.timeout) {
                    Ok(p) => return Ok(p),
                    Err(mut f) => {
                        if f.fatal {
                            self.dead = true;
                        }
                        let retry = f.kind == "run" && !f.fatal;
                        f.message = format!("{title}: {}", f.message);
                        last = Some(f);
                        if !retry {
                            break;
                        }
                    }
                }
            }
            // a library that expects the bench to define `vcc` and the like: define what can be guessed, and go again
            let fresh: Vec<(String, f64)> = last
                .as_ref()
                .filter(|f| f.kind == "load")
                .map(|f| undefined_params(&f.message))
                .unwrap_or_default()
                .into_iter()
                .filter(|n| !self.params.iter().any(|p| &p.0 == n))
                .filter_map(|n| param_guess(&n).map(|v| (n, v)))
                .collect();
            if fresh.is_empty() {
                break;
            }
            self.params.extend(fresh);
        }
        Err(last.unwrap())
    }
}

fn nofail(msg: &str) -> NgFail {
    NgFail { kind: "run", message: msg.into(), deck_line: None, lines: vec![], fatal: false }
}

fn sig(x: f64) -> f64 {
    if !x.is_finite() || x == 0.0 {
        return x;
    }
    format!("{x:.3e}").parse().unwrap_or(x)
}

/// A supply voltage as the user text writes it: at least one decimal (`2.0 V`, `5.5 V`, `4.75 V`).
fn volts(x: f64) -> String {
    if (x - x.round()).abs() < 1e-9 {
        format!("{x:.1}")
    } else {
        format!("{x}")
    }
}

/// A time as a short number with its unit (`4.08 ns`), for the user text (`how`).
fn ns_of(x: f64) -> String {
    format!("{}s", eng(x).trim())
}

/// "4.7 µ" style number (3 significant digits, SI prefix).
fn eng(x: f64) -> String {
    if x == 0.0 || !x.is_finite() {
        return format!("{x} ");
    }
    let pre = ["f", "p", "n", "µ", "m", "", "k", "M", "G", "T"];
    let mut e = ((x.abs().log10() / 3.0).floor() as i32).clamp(-5, 4);
    let mut v = x / 10f64.powi(3 * e);
    if v.abs() >= 999.5 && e < 4 {
        e += 1;
        v = x / 10f64.powi(3 * e);
    }
    let s = if v.abs() >= 100.0 { format!("{v:.0}") } else if v.abs() >= 10.0 { format!("{v:.1}") } else { format!("{v:.2}") };
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
    format!("{s} {}", pre[(e + 5) as usize])
}

// ------------------------------------------------------------------------------------------------------ MOSFET: model

/// Level-1 (Shichman-Hodges, as ngspice and the live engine) drain current of the intrinsic device.
pub fn mos1_id(vgs: f64, vds: f64, vto: f64, kp: f64, lambda: f64) -> f64 {
    let vgst = vgs - vto;
    if vgst <= 0.0 || vds <= 0.0 {
        return 0.0;
    }
    if vds < vgst {
        kp * (vgst * vds - 0.5 * vds * vds) * (1.0 + lambda * vds)
    } else {
        0.5 * kp * vgst * vgst * (1.0 + lambda * vds)
    }
}

/// Drain current with a series drain resistance `rd` (the engine's RD): the current at which the internal Vds is
/// `vds - Id rd`. Bisection: the intrinsic current falls as Id rises.
pub fn mos1_id_rd(vgs: f64, vds: f64, vto: f64, kp: f64, lambda: f64, rd: f64) -> f64 {
    let hi = mos1_id(vgs, vds, vto, kp, lambda);
    if rd <= 0.0 || hi <= 0.0 {
        return hi;
    }
    let (mut a, mut b) = (0.0, hi);
    for _ in 0..50 {
        let m = 0.5 * (a + b);
        // current the intrinsic part would carry with this much voltage left over
        let f = mos1_id(vgs, (vds - m * rd).max(0.0), vto, kp, lambda) - m;
        if f > 0.0 {
            a = m;
        } else {
            b = m;
        }
    }
    0.5 * (a + b)
}

/// One measured curve: x/y points and a weight.
#[derive(Clone, Debug)]
pub struct Curve {
    /// fixed gate voltage (output curves) or fixed drain voltage (the transfer curve)
    pub fixed: f64,
    /// true: Id(Vgs) at Vds = `fixed`; false: Id(Vds) at Vgs = `fixed`
    pub transfer: bool,
    pub pts: Vec<(f64, f64)>,
    pub weight: f64,
}

#[derive(Clone, Debug)]
pub struct MosFit {
    pub vto: f64,
    pub kp: f64,
    pub lambda: f64,
    pub rd: f64,
    /// RMS of the normalised current error over all curves
    pub rms: f64,
    /// worst single normalised error
    pub worst: f64,
    /// error of the on-resistance (highest-gate point of the transfer curve), relative
    pub rds_err: f64,
    /// vendor and model resistance at that point
    pub rds_vendor: f64,
    pub rds_model: f64,
    pub vgs_on: f64,
}

fn curve_scale(c: &Curve) -> f64 {
    c.pts.iter().fold(0.0_f64, |m, p| m.max(p.1.abs()))
}

fn mos_residuals(curves: &[Curve], vto: f64, kp: f64, lambda: f64, rd: f64) -> Vec<f64> {
    let mut r = vec![];
    for c in curves {
        let floor = 0.03 * curve_scale(c);
        let w = c.weight.sqrt();
        for &(x, y) in &c.pts {
            let (vgs, vds) = if c.transfer { (x, c.fixed) } else { (c.fixed, x) };
            let m = mos1_id_rd(vgs, vds, vto, kp, lambda, rd);
            r.push(w * (m - y) / (y.abs() + floor));
        }
    }
    r
}

/// Initial threshold and gain from the low-Vds transfer curve: Id = KP Vds (Vgs - VTO) in the triode region, so the steepest
/// part of Id(Vgs) is a line with slope KP Vds and intercept VTO.
fn mos_start(transfer: &Curve) -> Option<(f64, f64, f64)> {
    let p = &transfer.pts;
    if p.len() < 5 {
        return None;
    }
    let vds = transfer.fixed.max(1e-3);
    let (mut best, mut bk) = (0.0, 0usize);
    for k in 1..p.len() {
        let s = (p[k].1 - p[k - 1].1) / (p[k].0 - p[k - 1].0).max(1e-12);
        if s > best {
            best = s;
            bk = k;
        }
    }
    if best <= 0.0 {
        return None;
    }
    let (x, y) = (0.5 * (p[bk].0 + p[bk - 1].0), 0.5 * (p[bk].1 + p[bk - 1].1));
    let vto = x - y / best;
    let kp = best / vds;
    // series resistance guess: a quarter of the on-resistance at the end of the curve
    let last = p[p.len() - 1];
    let rds = if last.1 > 0.0 { vds / last.1 } else { 1.0 };
    Some((vto, kp, 0.25 * rds))
}

/// Fit VTO, KP, LAMBDA and RD to the curves (`curves[0]` is the transfer curve).
pub fn fit_mos(curves: &[Curve]) -> Option<MosFit> {
    let t = curves.first().filter(|c| c.transfer)?;
    let (vto0, kp0, rd0) = mos_start(t)?;
    // x = ln(vto + 6), ln kp, ln lambda, ln rd
    let lo = [(0.02f64).ln(), (1e-5f64).ln(), (1e-4f64).ln(), (1e-6f64).ln()];
    let hi = [(30.0f64).ln(), (1e6f64).ln(), (2.0f64).ln(), (100.0f64).ln()];
    let resid = |x: &[f64]| mos_residuals(curves, x[0].exp() - 6.0, x[1].exp(), x[2].exp(), x[3].exp());
    let mut best: Option<(Vec<f64>, f64)> = None;
    for (dv, kf, lam, rf) in [(0.0_f64, 1.0_f64, 0.02_f64, 1.0_f64), (0.0, 1.0, 0.02, 0.2), (0.5, 0.5, 0.05, 2.0), (-0.5, 2.0, 0.01, 0.5)] {
        let x0 = [((vto0 + dv).max(-5.9) + 6.0).ln(), (kp0 * kf).max(1e-5).ln(), lam.ln(), (rd0 * rf).max(1e-6).ln()];
        let (x, cost) = crate::equiv::lm(&x0, &lo, &hi, &resid, 60);
        if cost.is_finite() && best.as_ref().is_none_or(|b| cost < b.1) {
            best = Some((x, cost));
        }
    }
    let (x, _) = best?;
    let (vto, kp, lambda, rd) = (x[0].exp() - 6.0, x[1].exp(), x[2].exp(), x[3].exp());
    let r = mos_residuals(curves, vto, kp, lambda, rd);
    // the weights are inside the residuals; report the plain RMS and worst
    let wsum: f64 = curves.iter().map(|c| c.weight * c.pts.len() as f64).sum();
    let rms = (r.iter().map(|v| v * v).sum::<f64>() / wsum.max(1e-30)).sqrt();
    let worst = r.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
    let last = t.pts[t.pts.len() - 1];
    let (rv, rm) = (t.fixed / last.1.max(1e-30), t.fixed / mos1_id_rd(last.0, t.fixed, vto, kp, lambda, rd).max(1e-30));
    Some(MosFit { vto, kp, lambda, rd, rms, worst, rds_err: (rm / rv - 1.0).abs(), rds_vendor: rv, rds_model: rm, vgs_on: last.0 })
}

// ------------------------------------------------------------------------------------------------------ MOSFET: measurement

/// Bench lines tying the pins of a MOSFET-like subcircuit: nodes `d`, `g`, source `0`, thermal pins `t` (25 V).
fn mos_nodes(names: &[String]) -> Option<(Vec<String>, usize, usize, usize, bool)> {
    let roles: Vec<Role> = names.iter().map(|n| role(n)).collect();
    let count = |r: Role| roles.iter().filter(|&&x| x == r).count();
    if count(Role::Drain) != 1 || count(Role::Gate) != 1 || count(Role::Source) < 1 {
        return None;
    }
    if roles.iter().any(|r| matches!(r, Role::Other | Role::Ground | Role::Supply)) {
        return None;
    }
    let mut nodes = vec![];
    let (mut d, mut g, mut s) = (0, 0, usize::MAX);
    let mut thermal = false;
    for (k, r) in roles.iter().enumerate() {
        nodes.push(match r {
            Role::Drain => {
                d = k;
                "d".to_string()
            }
            Role::Gate => {
                g = k;
                "g".to_string()
            }
            Role::Source => {
                if s == usize::MAX {
                    s = k;
                }
                "0".to_string()
            }
            Role::SourceAlias | Role::Bulk => "0".to_string(),
            Role::Thermal => {
                thermal = true;
                "t".to_string()
            }
            _ => unreachable!(),
        });
    }
    Some((nodes, d, g, s, thermal))
}

fn mos_src(vd: f64, vg: f64, thermal: bool, ac_g: bool, ac_d: bool) -> Vec<String> {
    let mut v = vec![
        format!("VD d 0 DC {vd}{}", if ac_d { " AC 1" } else { "" }),
        format!("VG g 0 DC {vg}{}", if ac_g { " AC 1" } else { "" }),
    ];
    if thermal {
        v.push(format!("VT t 0 DC {T_AMB}"));
    }
    v
}

/// Everything measured about one MOSFET-like subcircuit.
#[derive(Debug, Default)]
pub struct MosData {
    pub pchannel: bool,
    pub curves: Vec<Curve>,
    pub vds_cap: f64,
    pub ciss: f64,
    pub crss: f64,
    pub coss: f64,
    /// forward drop of the body diode at 1 A (or 0.1 A), volts, and the current it was read at
    pub vf: Option<(f64, f64)>,
    /// forward drop at 10 A when reached
    pub vf10: Option<f64>,
    pub bv: Option<f64>,
}

/// Smallest `x` at which `y` reaches `level` (rising curves), log-interpolated in y.
fn x_at_level(pts: &[(f64, f64)], level: f64) -> Option<f64> {
    for w in pts.windows(2) {
        let ((x0, y0), (x1, y1)) = (w[0], w[1]);
        if y0 < level && y1 >= level {
            let f = if y1 > y0 { (level.ln() - y0.max(1e-30).ln()) / (y1.max(1e-30).ln() - y0.max(1e-30).ln()) } else { 0.0 };
            return Some(x0 + (x1 - x0) * f.clamp(0.0, 1.0));
        }
    }
    None
}

/// The sources of a static sweep of `var` as a slow transient from the unpowered state: the fixed ones rise in 0.1 ms,
/// the swept one runs from `a` to `b` between 0.2 ms and 10.2 ms.
fn ramp_sources(src: &[String], var: &str, a: f64, b: f64) -> Vec<String> {
    src.iter()
        .map(|l| {
            let w: Vec<&str> = l.split_whitespace().collect();
            match w[..] {
                [n, p, m, ..] if n.eq_ignore_ascii_case(var) => format!("{n} {p} {m} PWL(0 {a} 0.2m {a} 10.2m {b})"),
                [n, p, m, dc, v] if n.starts_with(['V', 'v']) && dc.eq_ignore_ascii_case("dc") => format!("{n} {p} {m} PWL(0 0 0.1m {v})"),
                _ => l.clone(),
            }
        })
        .collect()
}

/// A current between two points of a ramp, `f` of the way: on a straight line of ln(i), which a junction follows and a
/// channel is close to over a short step. A change of sign or a zero is read on a straight line of i.
fn current_between(a: f64, b: f64, f: f64) -> f64 {
    if a * b > 0.0 {
        a * (b / a).powf(f)
    } else {
        a + f * (b - a)
    }
}

/// The traces of such a transient at the points of the static sweep, each read between its two neighbours in time.
fn at_sweep_points(p: &Plot, a: f64, b: f64, step: f64) -> Plot {
    let n = ((b - a) / step).round().max(1.0) as usize;
    let mut out = Plot { x: (0..=n).map(|k| a + step * k as f64).collect(), ..Default::default() };
    let at: Vec<(usize, f64)> = (0..=n)
        .map(|k| {
            let t = 0.2e-3 + 10e-3 * k as f64 / n as f64;
            let i = p.x.partition_point(|&x| x < t).clamp(1, p.x.len() - 1);
            let d = p.x[i] - p.x[i - 1];
            (i, if d > 0.0 { ((t - p.x[i - 1]) / d).clamp(0.0, 1.0) } else { 1.0 })
        })
        .collect();
    for (name, v) in p.v.iter().filter(|(_, v)| v.len() == p.x.len()) {
        out.v.insert(name.clone(), at.iter().map(|&(i, f)| if name.starts_with("i(") { current_between(v[i - 1], v[i], f) } else { v[i - 1] + f * (v[i] - v[i - 1]) }).collect());
    }
    out
}

fn sweep(rig: &mut PinRig, title: &str, src: &[String], var: &str, a: f64, b: f64, step: f64) -> Result<Plot, NgFail> {
    if rig.gentle {
        // a power stage whose static sweep never ends solves a slow ramp in a second; a part that fails the ramp gets the
        // static sweep below, started beside zero
        match rig.run(title, &ramp_sources(src, var, a, b), ".tran 50u 10.2m 0 50u uic") {
            Ok(p) if p.x.len() > 2 => return Ok(at_sweep_points(&p, a, b, step)),
            Err(e) if e.fatal || rig.dead => return Err(e),
            _ => {}
        }
    }
    let a = if rig.gentle && a == 0.0 { a + 0.5 * step } else { a };
    rig.run(title, src, &format!(".dc {var} {a} {b} {step}"))
}

/// The breakdown voltage below 60 V: Vds at which the off device (Vgs = 0) passes 1 mA. A model that hangs or fails higher up
/// is not worth the wait, so the sweep stops at 60 V; a part with no breakdown there is a high-voltage part. The nodes in
/// `open` get 1 GOhm to ground.
fn breakdown(rig: &mut PinRig, sgn: f64, thermal: bool, open: &[String]) -> Result<Option<f64>, NgFail> {
    let mut src = mos_src(0.0, 0.0, thermal, false, false);
    if rig.gentle {
        // 1 kOhm between the source and the drain: past the breakdown the current stays below 60 mA
        src[0] = "VD vb 0 DC 0".into();
        src.push("RB vb d 1k".into());
    }
    src.extend(open.iter().map(|x| format!("R{x} {x} 0 1e9")));
    match sweep(rig, "mos breakdown", &src, "VD", 0.0, sgn * 60.0, sgn * 1.0) {
        Ok(p) => {
            let vd = if rig.gentle { p.get("v(d)").cloned() } else { None };
            Ok(p.get("i(vd)").and_then(|id| {
                let pts: Vec<(f64, f64)> = vd.as_ref().unwrap_or(&p.x).iter().zip(id).map(|(&x, &i)| (sgn * x, -sgn * i)).collect();
                x_at_level(&pts, 1e-3)
            }))
        }
        Err(f) if f.fatal => Err(f),
        Err(_) => Ok(None),
    }
}

/// The drain voltage of the capacitance benches: 40 % of the breakdown voltage; 30 V for a part that does not break down
/// below 60 V.
fn bench_voltage(bv: Option<f64>) -> f64 {
    bv.map_or(30.0, |b| (0.4 * b).clamp(4.0, 30.0))
}

pub fn measure_mos(rig: &mut PinRig, thermal: bool) -> Result<MosData, NgFail> {
    let mut data = MosData::default();
    let vg_max = 20.0;
    // polarity: n-channel conducts for positive Vgs
    let mut sgn = 1.0;
    let mut transfer = None;
    for s in [1.0, -1.0] {
        let p = sweep(rig, "mos transfer", &mos_src(0.1 * s, 0.0, thermal, false, false), "VG", 0.0, s * vg_max, s * 0.1)?;
        let id = p.get("i(vd)").ok_or_else(|| nofail("no i(vd) in the transfer sweep"))?;
        let pts: Vec<(f64, f64)> = p.x.iter().zip(id).map(|(&x, &i)| (s * x, -s * i)).collect();
        let imax = pts.iter().fold(0.0_f64, |m, p| m.max(p.1));
        if imax > 1e-3 && pts.iter().all(|p| p.1.is_finite()) {
            sgn = s;
            transfer = Some(pts);
            break;
        }
    }
    let Some(tr) = transfer else { return Err(nofail("no drain current (1 mA) for Vgs between -20 V and 20 V at Vds = 0.1 V")) };
    data.pchannel = sgn < 0.0;
    // gate levels for the output curves: just above the threshold, mid, and a hard drive
    let imax = tr.iter().fold(0.0_f64, |m, p| m.max(p.1));
    let vth = x_at_level(&tr, 1e-3 * imax).unwrap_or(2.0);
    let vhi = tr.iter().filter(|p| p.1 >= 0.97 * imax).map(|p| p.0).fold(vg_max, f64::min).clamp(vth + 2.0, vg_max);
    let gates = [vth + 0.25 * (vhi - vth), vth + 0.55 * (vhi - vth), vhi];
    data.curves.push(Curve { fixed: 0.1, transfer: true, pts: tr.iter().cloned().filter(|p| p.0 <= vhi + 1e-9).collect(), weight: 1.5 });
    for vg in gates {
        let p = sweep(rig, "mos output", &mos_src(0.0, sgn * vg, thermal, false, false), "VD", 0.0, sgn * 10.0, sgn * 0.1)?;
        let id = p.get("i(vd)").ok_or_else(|| nofail("no i(vd) in the output sweep"))?;
        let pts: Vec<(f64, f64)> = p.x.iter().zip(id).map(|(&x, &i)| (sgn * x, -sgn * i)).filter(|q| q.0 >= 0.0).collect();
        data.curves.push(Curve { fixed: vg, transfer: false, pts, weight: 0.7 });
    }
    data.bv = breakdown(rig, sgn, thermal, &[])?;
    data.vds_cap = bench_voltage(data.bv);
    // capacitances at Vds = vds_cap, Vgs = 0, 1 MHz
    let w = 2.0 * std::f64::consts::PI * 1e6;
    let ac = format!(".ac lin 1 1e6 1e6");
    let pa = rig.run("mos ciss", &mos_src(sgn * data.vds_cap, 0.0, thermal, true, false), &ac)?;
    let ig = pa.cget("i(vg)").ok_or_else(|| nofail("no i(vg) in the AC run"))?;
    data.ciss = ig.first().map(|c| c.1.abs() / w).unwrap_or(0.0);
    let pb = rig.run("mos crss", &mos_src(sgn * data.vds_cap, 0.0, thermal, false, true), &ac)?;
    let ig = pb.cget("i(vg)").ok_or_else(|| nofail("no i(vg) in the AC run"))?;
    data.crss = ig.first().map(|c| c.1.abs() / w).unwrap_or(0.0);
    let id = pb.cget("i(vd)").ok_or_else(|| nofail("no i(vd) in the AC run"))?;
    data.coss = id.first().map(|c| c.1.abs() / w).unwrap_or(0.0);
    // body diode: reverse conduction with the gate off, to 2 V
    let pr = sweep(rig, "mos body diode", &mos_src(0.0, 0.0, thermal, false, false), "VD", 0.0, -sgn * 2.0, -sgn * 0.01)?;
    if let Some(id) = pr.get("i(vd)") {
        // reverse current flows out of the drain: positive in i(vd) for an n-channel part
        let pts: Vec<(f64, f64)> = pr.x.iter().zip(id).map(|(&x, &i)| (-sgn * x, sgn * i)).collect();
        for (cur, slot) in [(1.0, 0), (0.1, 1)] {
            if let Some(v) = x_at_level(&pts, cur) {
                if slot == 0 || data.vf.is_none() {
                    data.vf = Some((v, cur));
                }
                if slot == 0 {
                    break;
                }
            }
        }
        data.vf10 = x_at_level(&pts, 10.0);
    }
    Ok(data)
}

/// Built-in potential (V) and grading of the junction between drain and body in the MOSFET records: the engine's defaults,
/// written into each record beside the capacitance they belong to.
pub(crate) const JUNCTION_PB: f64 = 0.8;
pub(crate) const JUNCTION_MJ: f64 = 0.5;

/// A junction capacitance at 0 V from its value `c` at the reverse voltage `v`: the engine's `C0 / (1 + v / pb)^mj`
/// turned around.
pub(crate) fn junction_at_0(c: f64, v: f64) -> f64 {
    c * (1.0 + v.max(0.0) / JUNCTION_PB).powf(JUNCTION_MJ)
}

/// The drain junction of an `nmos` / `pmos` record whose drain-source capacitance is `cds` at the drain voltage `vds`.
pub(crate) fn drain_junction(cds: f64, vds: f64) -> [(&'static str, f64); 3] {
    [("cbd", junction_at_0(cds, vds)), ("pb", JUNCTION_PB), ("mj", JUNCTION_MJ)]
}

/// The reason a MOSFET fit is over its limits (None when it is within them).
pub fn mos_fit_problem(f: &MosFit) -> Option<String> {
    if f.rms > MAX_MOS_RMS {
        return Some(format!("mos-no-fit: the best level-1 MOSFET is off by {:.0} % RMS in drain current (limit {:.0} %)", f.rms * 100.0, MAX_MOS_RMS * 100.0));
    }
    if f.rds_err > MAX_RDS_ERR {
        return Some(format!("mos-no-fit: the on-resistance of the best fit is off by {:.0} % (limit {:.0} %)", f.rds_err * 100.0, MAX_RDS_ERR * 100.0));
    }
    None
}

/// The record for a measured and fitted MOSFET, or the reason there is none (over the limit is refused here).
pub fn mos_record(job: &EquivJob, d: &MosData, f: &MosFit, pins: [usize; 3]) -> Result<EquivOut, String> {
    match mos_fit_problem(f) {
        Some(m) => Err(m),
        None => Ok(mos_record_any(job, d, f, pins)),
    }
}

/// The record for a measured and fitted MOSFET even when it misses its limit: `limit` is set and `over_limit` says
/// so, so the automatic run can keep the best candidate and `models equiv` can refuse it as before.
pub fn mos_record_any(job: &EquivJob, d: &MosData, f: &MosFit, pins: [usize; 3]) -> EquivOut {
    let cgd = d.crss.max(0.0);
    let cgs = (d.ciss - d.crss).max(0.0);
    let cds = (d.coss - d.crss).max(0.0);
    let mut p: BTreeMap<String, f64> = BTreeMap::new();
    let sign = if d.pchannel { -1.0 } else { 1.0 };
    p.insert("vto".into(), sig(sign * f.vto));
    p.insert("kp".into(), sig(f.kp));
    p.insert("lambda".into(), sig(f.lambda));
    if f.rd > 1e-6 {
        p.insert("rd".into(), sig(f.rd));
    }
    if cgs > 0.0 {
        p.insert("cgs".into(), sig(cgs));
    }
    if cgd > 0.0 {
        p.insert("cgd".into(), sig(cgd));
    }
    if cds > 0.0 {
        p.extend(drain_junction(cds, d.vds_cap).map(|(k, v)| (k.to_string(), sig(v))));
    }
    // body diode: the bulk-drain junction (b = s) with N = 1, IS from the drop at 1 A (or 0.1 A)
    p.insert("bodyDiode".into(), 0.0);
    let mut diode = "body diode: engine default".to_string();
    if let Some((vf, cur)) = d.vf {
        let is = (cur * (-vf / VT).exp()).clamp(1e-18, 1e-6);
        p.insert("is".into(), sig(is));
        let pred10 = VT * (10.0 / is).ln();
        diode = match d.vf10 {
            Some(v10) => format!("body diode {:.2} V at {} A (vendor {:.2} V at 10 A, model {:.2} V)", vf, cur, v10, pred10),
            None => format!("body diode {:.2} V at {} A", vf, cur),
        };
    }
    let rds = f.rds_vendor;
    let over = mos_fit_problem(f);
    let mut how = format!(
        "{}-channel power MOSFET: VTO {:.2} V, KP {} A/V², RD {}Ω, lambda {:.4}, Cgs {}F, Cgd {}F, Cds {}F at {:.0} V. {}. Level-1 curves within {:.0} % of the vendor Id(Vgs) and Id(Vds) (RMS), Rds(on) {}Ω vs vendor {}Ω at Vgs {:.1} V",
        if d.pchannel { "p" } else { "n" },
        sign * f.vto,
        eng(f.kp).trim(),
        eng(f.rd),
        f.lambda,
        eng(cgs),
        eng(cgd),
        eng(cds),
        d.vds_cap,
        diode,
        (f.rms * 100.0).ceil().max(1.0),
        eng(f.rds_model),
        eng(rds),
        f.vgs_on
    );
    if let Some(m) = &over {
        how = format!("{how}. Over the limit: {m}");
    }
    let mut equiv = Map::new();
    equiv.insert("type".into(), json!(if d.pchannel { "pmos" } else { "nmos" }));
    equiv.insert("variant".into(), json!("power"));
    equiv.insert("p".into(), json!(p));
    equiv.insert("pins".into(), json!(pins));
    EquivOut {
        id: job.id.clone(),
        mpn: job.mpn.clone(),
        kind: job.kind.clone(),
        status: "fit".into(),
        family: "mos".into(),
        equiv: Some(Value::Object(equiv)),
        err: sig(f.rms),
        max: sig(f.worst),
        band: (0.0, 0.0),
        limit: MAX_MOS_RMS,
        over_limit: over.is_some(),
        how,
        ..Default::default()
    }
}

// ------------------------------------------------------------------------------------------------------ logic

/// What a gate part number is: engine block kind, number of inputs, and the supply it is run at.
#[derive(Clone, Debug, PartialEq)]
pub struct Gate {
    pub kind: &'static str,
    pub inputs: usize,
    pub vdd: f64,
    /// a buffer maps onto an `and` with both inputs on the one pin
    pub buffer: bool,
}

/// Function code from a part number: `SN74AC08` -> 8, `5400` -> 0, `74HC00A` -> 0, `CD74HCT86` -> 86, `SN74LVC1G04` -> 4
/// (single-gate packages `1G`), None when the name has no 54/74 function code.
fn function_code(mpn: &str) -> Option<(u32, f64)> {
    let u: String = mpn.trim().to_ascii_uppercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let b = u.as_bytes();
    let mut i = 0;
    while i + 1 < b.len() {
        if (&b[i..i + 2] == b"74" || &b[i..i + 2] == b"54") && (i == 0 || !b[i - 1].is_ascii_digit()) {
            let mut j = i + 2;
            let fam_start = j;
            while j < b.len() && b[j].is_ascii_alphabetic() {
                j += 1;
            }
            let fam = &u[fam_start..j];
            // single-gate packages: 74LVC1G04
            let mut k = j;
            if k + 1 < b.len() && matches!(b[k], b'1' | b'2' | b'3') && b[k + 1] == b'G' {
                k += 2;
            }
            let d: String = u[k..].chars().take_while(|c| c.is_ascii_digit()).collect();
            if d.is_empty() || d.len() > 3 {
                return None;
            }
            let vdd = if fam.starts_with("LV") || fam.starts_with("ALVC") || fam.starts_with("LCX") || fam == "VHC" && false { 3.3 } else if fam.starts_with("AUC") || fam.starts_with("AUP") { 1.8 } else { 5.0 };
            // the digits must end the function field: a letter suffix (A, N, D...) is fine, more digits are not
            return d.parse().ok().map(|c| (c, vdd));
        }
        i += 1;
    }
    None
}

/// The gate a part is, from its name and its pin list (the pins tell the number of inputs).
pub fn gate_of(mpn: &str, names: &[String]) -> Option<Gate> {
    let up = mpn.trim().to_ascii_uppercase();
    let (kind, buffer, vdd) = if let Some((code, vdd)) = function_code(mpn) {
        let (k, buf) = match code {
            0 | 3 | 37 | 38 | 132 => ("nand", false),
            2 | 28 | 33 => ("nor", false),
            4 | 5 | 6 | 14 | 16 | 19 | 1004 => ("not", false),
            7 | 17 | 34 | 35 => ("and", true),
            8 | 9 => ("and", false),
            32 => ("or", false),
            86 => ("xor", false),
            _ => return None,
        };
        (k, buf, vdd)
    } else {
        // generic library names: AND2, NAND2, OR2, NOR2, XOR2, INV, NOT, BUF
        let n = up.trim_end_matches(|c: char| c.is_ascii_digit() || c == '_');
        let (k, buf) = match n {
            "AND" => ("and", false),
            "NAND" => ("nand", false),
            "OR" => ("or", false),
            "NOR" => ("nor", false),
            "XOR" => ("xor", false),
            "INV" | "NOT" | "INVERTER" => ("not", false),
            "BUF" | "BUFFER" => ("and", true),
            _ => return None,
        };
        (k, buf, 5.0)
    };
    let inputs = if kind == "not" || buffer { 1 } else { 2 };
    gate_pins(names, inputs).map(|_| Gate { kind, inputs, vdd, buffer })
}

/// Subcircuit pin per engine pin: inputs first, then the output, for a gate with `inputs` inputs; the other pins must be
/// supply / ground names. None when the pin names are not a plain gate.
pub fn gate_pins(names: &[String], inputs: usize) -> Option<Vec<usize>> {
    let u: Vec<String> = names.iter().map(|n| n.trim().to_ascii_uppercase()).collect();
    let find = |cands: &[&str]| -> Option<usize> {
        let hits: Vec<usize> = u.iter().enumerate().filter(|(_, n)| cands.contains(&n.as_str())).map(|(i, _)| i).collect();
        (hits.len() == 1).then(|| hits[0])
    };
    let out = find(&["Y", "OUT", "1Y", "Y1", "O", "OUTPUT", "Q", "X"])?;
    let mut pins = vec![];
    if inputs == 1 {
        pins.push(find(&["A", "IN", "1A", "A1", "IN1", "INPUT", "I"])?);
    } else {
        // the two-input name sets: A B | IN1 IN2 | 1A 1B | A1 B1 | I0 I1
        let sets: [[&str; 2]; 5] = [["A", "B"], ["IN1", "IN2"], ["1A", "1B"], ["A1", "B1"], ["I0", "I1"]];
        let (a, b) = sets.iter().find_map(|s| Some((find(&[s[0]])?, find(&[s[1]])?)))?;
        pins.push(a);
        pins.push(b);
    }
    pins.push(out);
    // every other pin is a supply or ground
    for (k, n) in u.iter().enumerate() {
        if !pins.contains(&k) && !matches!(role(n), Role::Supply | Role::Ground) {
            return None;
        }
    }
    Some(pins)
}

/// Truth table of the gate kind for inputs (a, b).
pub fn gate_out(kind: &str, a: bool, b: bool) -> bool {
    match kind {
        "not" => !a,
        "and" => a && b,
        "or" => a || b,
        "nand" => !(a && b),
        "nor" => !(a || b),
        "xor" => a != b,
        _ => false,
    }
}

/// Measure the vendor truth table at the family's supply; the number of rows that agree with the gate and the rows.
pub fn measure_gate(rig: &mut PinRig, names: &[String], g: &Gate, pins: &[usize]) -> Result<(usize, usize), NgFail> {
    let vdd = g.vdd;
    let mut src = vec![];
    // nodes: inputs a/b, output y, supply s, ground 0
    for (k, n) in names.iter().enumerate() {
        rig.nodes[k] = match role(n) {
            Role::Ground => "0".into(),
            Role::Supply => "vs".into(),
            _ => {
                if k == pins[pins.len() - 1] {
                    "y".into()
                } else if k == pins[0] {
                    "a".into()
                } else {
                    "b".into()
                }
            }
        };
    }
    src.push(format!("VS vs 0 DC {vdd}"));
    src.push("RL y 0 1Meg".to_string());
    let combos: Vec<(bool, bool)> = if g.inputs == 1 { vec![(false, false), (true, false)] } else { vec![(false, false), (true, false), (false, true), (true, true)] };
    let (mut ok, mut rows) = (0, 0);
    for (a, b) in combos {
        let mut s = src.clone();
        s.push(format!("VA a 0 DC {}", if a { vdd } else { 0.0 }));
        if g.inputs == 2 {
            s.push(format!("VB b 0 DC {}", if b { vdd } else { 0.0 }));
        }
        let p = rig.run("gate truth table", &s, ".op")?;
        let y = p.get("v(y)").and_then(|v| v.first().copied()).ok_or_else(|| nofail("no v(y) in the operating point"))?;
        rows += 1;
        let want = gate_out(g.kind, a, if g.buffer { a } else { b });
        if (want && y > 0.7 * vdd) || (!want && y < 0.3 * vdd) {
            ok += 1;
        }
    }
    Ok((ok, rows))
}

/// Propagation delay (s) from a rising 50 % edge on input A to the next 50 % edge of the output, with the other input held
/// so that the output follows A; None when it cannot be read or is not between 0 and 200 ns.
pub fn measure_tpd(rig: &mut PinRig, names: &[String], g: &Gate, pins: &[usize]) -> Option<f64> {
    let vdd = g.vdd;
    for (k, n) in names.iter().enumerate() {
        rig.nodes[k] = match role(n) {
            Role::Ground => "0".into(),
            Role::Supply => "vs".into(),
            _ => {
                if k == pins[pins.len() - 1] {
                    "y".into()
                } else if k == pins[0] {
                    "a".into()
                } else {
                    "b".into()
                }
            }
        };
    }
    let mut src = vec![format!("VS vs 0 DC {vdd}"), "RL y 0 1Meg".to_string(), "CL y 0 1p".to_string()];
    src.push(format!("VA a 0 PULSE(0 {vdd} 10n 0.5n 0.5n 200n 400n)"));
    if g.inputs == 2 {
        // the level of B that lets the output follow A
        src.push(format!("VB b 0 DC {}", if matches!(g.kind, "and" | "nand") { vdd } else { 0.0 }));
    }
    let p = rig.run("gate delay", &src, ".tran 0.2n 120n").ok()?;
    let (a, y) = (p.get("v(a)")?, p.get("v(y)")?);
    let cross = |v: &Vec<f64>, from: usize| -> Option<f64> {
        let h = 0.5 * vdd;
        (from.max(1)..v.len()).find(|&k| (v[k - 1] - h) * (v[k] - h) <= 0.0 && v[k] != v[k - 1]).map(|k| p.x[k - 1] + (p.x[k] - p.x[k - 1]) * (h - v[k - 1]) / (v[k] - v[k - 1]))
    };
    let ta = cross(a, 1)?;
    let ia = p.x.iter().position(|&x| x >= ta)?;
    let tb = cross(y, ia.saturating_sub(1))?;
    let d = tb - ta;
    (d > 0.0 && d <= 200e-9).then_some(d)
}

/// The record of a verified gate. A part with its own supply and ground pins (VCC / GND, VDD / VSS, VCC / AGND ...)
/// runs as the powered engine `gate` variant (`nand2_p`, `inv_p`, `buf_p`, ...): the threshold and the output levels
/// follow the supply pins of the circuit, so the same record works at 1.8 V, 3.3 V and 5 V. A gate without supply pins
/// keeps the `logic` block with its own fixed supply value.
pub fn gate_record(job: &EquivJob, g: &Gate, pins: &[usize], tpd: Option<f64>, names: &[String]) -> EquivOut {
    let (vcc, gnd) = supply_pins(names);
    let delay_txt = match tpd {
        Some(d) => format!("{}s measured at 1 pF", eng(d).trim()),
        None => "10 ns (default)".to_string(),
    };
    if let (Some(vcc), Some(gnd)) = (vcc, gnd) {
        // the engine's powered gate variants: inputs, out, VCC, GND
        let base = match (g.kind, g.buffer) {
            ("not", _) => "inv",
            ("and", true) => "buf",
            ("and", false) => "and2",
            ("or", _) => "or2",
            ("nand", _) => "nand2",
            ("nor", _) => "nor2",
            ("xor", _) => "xor2",
            _ => "buf",
        };
        let variant = format!("{base}_p");
        let (fam, _) = logic_family(&job.mpn);
        // a Schmitt-trigger gate (7414 / 74132 function) keeps a hysteresis band at the family threshold
        let schmitt = matches!(function_code(&job.mpn), Some((14 | 132, _)));
        let mut p = Map::new();
        p.insert("family".into(), json!(fam));
        if let Some(d) = tpd {
            p.insert("tpd".into(), json!(sig(d)));
        }
        if schmitt {
            p.insert("schmitt".into(), json!(1));
        }
        let mut map = pins.to_vec();
        map.push(vcc);
        map.push(gnd);
        let fam_default = bs_engine::devices::ext::common::Family::parse(fam).map_or(10e-9, |f| f.tpd(g.vdd));
        let what = format!(
            "{}{} gate{}",
            if g.buffer { "buffer as " } else { "" },
            g.kind.to_ascii_uppercase(),
            if schmitt { " with a Schmitt-trigger input" } else { "" }
        );
        // the family's own snap threshold: mid-supply for the CMOS families and for an LVC part below 2.7 V, the TTL
        // 1.4 V above; a Schmitt-trigger input adds 7.5 % of VCC on each side of it
        let threshold = match fam {
            "hc" | "ahc" | "cd4000" => "threshold at half VCC",
            "hct" | "ls" => "TTL threshold 1.4 V",
            _ => "threshold at half VCC below 2.7 V and 1.4 V above",
        };
        let (vlo, vhi) = bs_engine::devices::ext::common::Family::parse(fam).map_or((2.0, 5.5), |f| f.vrange());
        let detail = format!(
            "{what} from the part name, truth table checked against the vendor model at {} V. Live block `gate` {variant}, family {fam}, powered from the part's own {} / {} pins: its input snaps at the family threshold ({}{}) and its output levels follow the supply in the circuit (supply range {} V to {} V); delay {} (family default {})",
            g.vdd,
            names[vcc],
            names[gnd],
            match fam {
                "hc" | "ahc" | "cd4000" => "half of VCC, the family input levels are 0.3 / 0.7 of VCC",
                "hct" | "ls" => "TTL 1.4 V, the family input levels are 0.8 / 2 V",
                _ => "half of VCC below 2.7 V and TTL 1.4 V above",
            },
            if schmitt { "; the Schmitt-trigger input adds 15 % of VCC of hysteresis" } else { "" },
            volts(vlo),
            volts(vhi),
            delay_txt,
            eng(fam_default).trim()
        );
        let mut ht = HowText::new(format!("Built from the part number, truth table checked at {} V", g.vdd));
        ht.figure(what);
        match tpd {
            Some(d) => {
                ht.figure(format!("delay {} measured", ns_of(d)));
            }
            None => {
                ht.assumed(format!("delay {}", ns_of(fam_default)));
            }
        }
        ht.figure(threshold);
        if schmitt {
            ht.figure("hysteresis 15 % of VCC");
        }
        ht.figure(format!("powered from {} and {}", names[vcc], names[gnd]));
        ht.figure(format!("output levels follow the supply from {} V to {} V", volts(vlo), volts(vhi)));
        return EquivOut {
            id: job.id.clone(),
            mpn: job.mpn.clone(),
            kind: job.kind.clone(),
            status: "fit".into(),
            family: "gate".into(),
            equiv: Some(json!({ "type": "gate", "variant": variant, "p": p, "pins": map })),
            err: 0.0,
            max: 0.0,
            band: (0.0, 0.0),
            how: ht.how(),
            detail,
            ..Default::default()
        };
    }
    // engine pin order: not: in, out; two-input: in1, in2, out. A buffer (and) takes its one input on both pins.
    let map: Vec<usize> = if g.buffer { vec![pins[0], pins[0], pins[1]] } else { pins.to_vec() };
    let mut p: BTreeMap<String, f64> = BTreeMap::new();
    p.insert("vdd".into(), g.vdd);
    if let Some(d) = tpd {
        p.insert("tpd".into(), sig(d));
    }
    let what = format!("{}{} gate", if g.buffer { "buffer as " } else { "" }, g.kind.to_ascii_uppercase());
    let detail = format!(
        "{what} from the part name, truth table checked against the vendor model at {} V. The live block has its own supply value and a threshold at half of it, delay {}",
        g.vdd, delay_txt
    );
    let mut ht = HowText::new(format!("Built from the part number, truth table checked at {} V", g.vdd));
    ht.figure(what);
    match tpd {
        Some(d) => {
            ht.figure(format!("delay {} measured", ns_of(d)));
        },
        None => {
            ht.assumed("delay 10 ns");
        }
    }
    ht.assumed(format!("threshold at half of {} V", g.vdd));
    ht.not_modelled("the threshold's change with the supply");
    EquivOut {
        id: job.id.clone(),
        mpn: job.mpn.clone(),
        kind: job.kind.clone(),
        status: "fit".into(),
        family: "logic".into(),
        equiv: Some(json!({ "type": g.kind, "p": p, "pins": map })),
        err: 0.0,
        max: 0.0,
        band: (0.0, 0.0),
        how: ht.how(),
        detail,
        ..Default::default()
    }
}

// ------------------------------------------------------------------------------------------------------ wide gates, flip-flops, counters

/// Letters after a 54/74 prefix when a function code follows (`SN74HCT20` -> "HCT", `74LS74` -> "LS", `SN74LVC1G11` -> "LVC",
/// `5474` -> "").
fn family_letters(mpn: &str) -> Option<String> {
    let u: String = mpn.trim().to_ascii_uppercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let b = u.as_bytes();
    let mut i = 0;
    while i + 1 < b.len() {
        if (&b[i..i + 2] == b"74" || &b[i..i + 2] == b"54") && (i == 0 || !b[i - 1].is_ascii_digit()) {
            let mut j = i + 2;
            while j < b.len() && b[j].is_ascii_alphabetic() {
                j += 1;
            }
            if j < b.len() && b[j].is_ascii_digit() {
                return Some(u[i + 2..j].to_string());
            }
        }
        i += 1;
    }
    None
}

/// The engine's logic family (`hc`, `hct`, `ahc`, `lvc`, `cd4000`, `ls`) and the supply the part is checked at, from the
/// part name: 74HC -> hc 5 V, 74HCT / 74ACT -> hct, 74AC / 74AHC -> ahc, 74LV* -> lvc 3.3 V, 74LS / ALS / S / F / plain TTL
/// -> ls, CD4000 / HEF4000 / MC14000 -> cd4000. A name that says nothing gives `hc` at 5 V.
pub fn logic_family(mpn: &str) -> (&'static str, f64) {
    let up = mpn.trim().to_ascii_uppercase();
    if let Some(f) = family_letters(mpn) {
        // 3.3 V families (LV, ALVC, LVC, LVT, LCX), 1.8 V AUC / AUP; the function code is not needed (SN74ALVCH162244 has a 6-digit one)
        let vdd = if f.starts_with("AUC") || f.starts_with("AUP") {
            1.8
        } else if f.starts_with("LV") || f.starts_with("ALV") || f.starts_with("LCX") {
            3.3
        } else {
            5.0
        };
        let fam = match f.as_str() {
            "HCT" | "HCTS" | "ACT" | "AHCT" | "ACTS" => "hct",
            "AC" | "AHC" | "ACS" => "ahc",
            "HC" | "HCS" | "C" => "hc",
            "" | "L" | "LS" | "ALS" | "AS" | "S" | "F" | "H" | "LSS" => "ls",
            x if x.starts_with("LV") || x.starts_with("ALVC") || x.starts_with("AUC") || x.starts_with("AUP") || x.starts_with("LCX") => "lvc",
            _ => "hc",
        };
        return (fam, vdd);
    }
    let cd = up.starts_with("CD4") || up.contains("HEF4") || up.starts_with("MC14") || up.starts_with("CD14") || {
        let b = up.as_bytes();
        b.len() >= 4 && b[..4].iter().all(|c| c.is_ascii_digit()) && b[0] == b'4'
    };
    if cd {
        return ("cd4000", 5.0);
    }
    ("hc", 5.0)
}

fn is_nc_name(n: &str) -> bool {
    let u = n.trim().to_ascii_uppercase();
    u == "NC" || u == "N.C." || u == "N/C" || (u.starts_with("NC") && u[2..].chars().all(|c| c.is_ascii_digit() || c == '_'))
}

/// Set the rig nodes: ground and supply pins to `0` / `vs`, NC pins to `0`, every other pin to what `f` says.
fn set_nodes(rig: &mut PinRig, names: &[String], f: &dyn Fn(usize) -> Option<String>) {
    for (k, n) in names.iter().enumerate() {
        rig.nodes[k] = match role(n) {
            Role::Ground => "0".into(),
            Role::Supply => "vs".into(),
            _ if is_nc_name(n) => "0".into(),
            _ => f(k).unwrap_or_else(|| "0".into()),
        };
    }
}

/// The only supply and the only ground pin of a part (None when there are none or several).
fn supply_pins(names: &[String]) -> (Option<usize>, Option<usize>) {
    let sup: Vec<usize> = (0..names.len()).filter(|&k| role(&names[k]) == Role::Supply).collect();
    let gnd: Vec<usize> = (0..names.len()).filter(|&k| role(&names[k]) == Role::Ground).collect();
    (if sup.len() == 1 { Some(sup[0]) } else { None }, if gnd.len() == 1 { Some(gnd[0]) } else { None })
}

/// Index of the one pin called any of `cands` (None when none or several do).
fn only_pin(u: &[String], cands: &[&str]) -> Option<usize> {
    let hits: Vec<usize> = u.iter().enumerate().filter(|(_, n)| cands.contains(&n.as_str())).map(|(i, _)| i).collect();
    (hits.len() == 1).then(|| hits[0])
}

/// A piecewise-linear source value list `PWL(t v t v ...)`.
fn pwl(points: &[(f64, f64)]) -> String {
    format!("PWL({})", points.iter().map(|(t, v)| format!("{t:e} {v}")).collect::<Vec<_>>().join(" "))
}

/// Value of a transient vector at time `t` (linear interpolation).
fn at(x: &[f64], v: &[f64], t: f64) -> Option<f64> {
    let k = x.partition_point(|&xx| xx < t);
    if k == 0 || k >= x.len() {
        return if x.len() == v.len() && !x.is_empty() && (t - x[x.len() - 1]).abs() < 1e-15 { v.last().copied() } else { None };
    }
    let (x0, x1) = (x[k - 1], x[k]);
    Some(if x1 > x0 { v[k - 1] + (v[k] - v[k - 1]) * (t - x0) / (x1 - x0) } else { v[k] })
}

/// A logic level from a voltage at supply `vdd`: Some(true) above 60 % (a TTL high is 3.4 V of 5), Some(false) below 40 %, None between.
fn level(v: f64, vdd: f64) -> Option<bool> {
    if v > 0.6 * vdd {
        Some(true)
    } else if v < 0.4 * vdd {
        Some(false)
    } else {
        None
    }
}

/// First 50 % crossing of `y` after time `t0` (None when there is none).
fn cross_after(x: &[f64], y: &[f64], t0: f64, vdd: f64) -> Option<f64> {
    let h = 0.5 * vdd;
    let from = x.partition_point(|&xx| xx < t0).max(1);
    (from..y.len()).find(|&k| (y[k - 1] - h) * (y[k] - h) <= 0.0 && y[k] != y[k - 1]).map(|k| x[k - 1] + (x[k] - x[k - 1]) * (h - y[k - 1]) / (y[k] - y[k - 1]))
}

fn median(v: &mut Vec<f64>) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    Some(v[v.len() / 2])
}

// ---------------------------------------------------------------------------------------------- gates with 3 to 8 inputs

/// Pins of a gate with 3 to 8 inputs: the input pins in order, the output, and the supply / ground pins if the part has them.
#[derive(Clone, Debug, PartialEq)]
pub struct WidePins {
    pub inputs: Vec<usize>,
    pub out: usize,
    pub vcc: Option<usize>,
    pub gnd: Option<usize>,
}

/// The input name sequences a wide gate may use, in the order they are tried.
const WIDE_SETS: &[&[&str]] = &[
    &["A", "B", "C", "D", "E", "F", "G", "H"],
    &["IN1", "IN2", "IN3", "IN4", "IN5", "IN6", "IN7", "IN8"],
    &["IN0", "IN1", "IN2", "IN3", "IN4", "IN5", "IN6", "IN7"],
    &["I1", "I2", "I3", "I4", "I5", "I6", "I7", "I8"],
    &["I0", "I1", "I2", "I3", "I4", "I5", "I6", "I7"],
    &["1A", "1B", "1C", "1D", "1E", "1F", "1G", "1H"],
    &["A1", "B1", "C1", "D1", "E1", "F1", "G1", "H1"],
    &["A1", "A2", "A3", "A4", "A5", "A6", "A7", "A8"],
    &["INA", "INB", "INC", "IND"],
];

/// The pins of a plain gate with 3 to 8 inputs (A B C Y, IN1 IN2 IN3 OUT, 1A 1B 1C 1Y ...) plus supply / ground; None for
/// anything else (a pin that is not an input, the output, a supply or a ground).
pub fn wide_pins(names: &[String]) -> Option<WidePins> {
    let u: Vec<String> = names.iter().map(|n| n.trim().to_ascii_uppercase()).collect();
    // output candidates by name; F is also an input name of 6-input gates, so every candidate is tried
    let outs: Vec<usize> = (0..u.len()).filter(|&k| ["Y", "OUT", "O", "Q", "F", "X", "Z", "1Y", "Y1", "OUTPUT"].contains(&u[k].as_str())).collect();
    for out in outs {
        for set in WIDE_SETS {
            let mut inputs = vec![];
            for nm in set.iter() {
                match only_pin(&u, &[*nm]) {
                    Some(k) if k != out => inputs.push(k),
                    _ => break,
                }
            }
            if inputs.len() < 3 {
                continue;
            }
            let rest_ok = (0..u.len()).all(|k| k == out || inputs.contains(&k) || matches!(role(&u[k]), Role::Supply | Role::Ground) || is_nc_name(&u[k]));
            if !rest_ok {
                continue;
            }
            let (vcc, gnd) = supply_pins(names);
            return Some(WidePins { inputs, out, vcc, gnd });
        }
    }
    None
}

/// Function of a wide gate over the low `n` bits of `bits`.
pub fn wide_fn(kind: &str, bits: u32, n: usize) -> bool {
    let m = if n >= 32 { u32::MAX } else { (1u32 << n) - 1 };
    match kind {
        "and" => bits & m == m,
        "nand" => bits & m != m,
        "or" => bits & m != 0,
        _ => bits & m == 0,
    }
}

/// The input combinations a wide gate is measured at: all of them up to 5 inputs, else all-0, all-1, every single 1, every
/// single 0 and the neighbouring pairs.
pub fn wide_rows(n: usize) -> Vec<u32> {
    let all = (1u32 << n) - 1;
    if n <= 5 {
        return (0..=all).collect();
    }
    let mut r = vec![0, all];
    for i in 0..n {
        r.push(1 << i);
        r.push(all ^ (1 << i));
        r.push((1 << i) | (1 << ((i + 1) % n)));
    }
    r.sort_unstable();
    r.dedup();
    r
}

/// Engine gate size that holds `n` inputs: and3 / and4 / and8 (5 to 8 inputs fill the 8 with copies of input 1, which an AND
/// or OR does not notice).
pub fn wide_size(n: usize) -> usize {
    match n {
        0..=3 => 3,
        4 => 4,
        _ => 8,
    }
}

/// Run the truth-table rows of a wide gate; `pull` puts a 1 kOhm pull-up to the supply on the output instead of the 1 Mohm load to
/// ground (an open-collector gate). Ok(Err(why)) when an output is not a logic level.
fn wide_table(rig: &mut PinRig, w: &WidePins, vdd: f64, pull: bool) -> Result<Result<Vec<(u32, bool)>, String>, NgFail> {
    let n = w.inputs.len();
    let mut rows: Vec<(u32, bool)> = vec![];
    for bits in wide_rows(n) {
        let mut src = vec![format!("VS vs 0 DC {vdd}"), if pull { "RL y vs 1k".to_string() } else { "RL y 0 1Meg".to_string() }];
        for i in 0..n {
            src.push(format!("VI{i} i{i} 0 DC {}", if bits >> i & 1 == 1 { vdd } else { 0.0 }));
        }
        let p = rig.run("wide gate truth table", &src, ".op")?;
        let y = p.get("v(y)").and_then(|v| v.first().copied()).ok_or_else(|| nofail("no v(y) in the operating point"))?;
        match level(y, vdd) {
            Some(l) => rows.push((bits, l)),
            None => return Ok(Err(format!("the output is {y:.2} V (not a logic level) with the inputs at {bits:0w$b}", w = n))),
        }
    }
    Ok(Ok(rows))
}

/// Which of AND, NAND, OR, NOR a measured table is.
fn wide_kind(rows: &[(u32, bool)], n: usize) -> Option<&'static str> {
    ["and", "nand", "or", "nor"].into_iter().find(|&kind| rows.iter().all(|&(b, y)| wide_fn(kind, b, n) == y))
}

/// Measure the gate's truth table at `vdd` and find which of AND, NAND, OR, NOR it is; the flag is true for an open-collector gate
/// (the table only shows with a pull-up on the output). Ok(Err(why)) when the table is none of them.
pub fn measure_wide(rig: &mut PinRig, names: &[String], w: &WidePins, vdd: f64) -> Result<Result<(&'static str, bool), String>, NgFail> {
    let n = w.inputs.len();
    let inputs = w.inputs.clone();
    let out = w.out;
    set_nodes(rig, names, &|k| if k == out { Some("y".to_string()) } else { inputs.iter().position(|&p| p == k).map(|i| format!("i{i}")) });
    let mut why = String::new();
    for pull in [false, true] {
        match wide_table(rig, w, vdd, pull)? {
            Ok(rows) => {
                if let Some(kind) = wide_kind(&rows, n) {
                    return Ok(Ok((kind, pull)));
                }
                if pull || rows.iter().any(|r| r.1) {
                    let ones: Vec<String> = rows.iter().filter(|r| r.1).take(4).map(|r| format!("{:0w$b}", r.0, w = n)).collect();
                    why = format!("the table is not AND, NAND, OR or NOR (output high at {}{})", ones.join(" "), if rows.iter().filter(|r| r.1).count() > 4 { " ..." } else { "" });
                    break;
                }
                // never high with the 1 Mohm load: an open collector, try the pull-up
                why = "the output never goes high".to_string();
            }
            Err(m) => {
                why = m;
                if pull {
                    break;
                }
            }
        }
    }
    Ok(Err(why))
}

/// Delay (s) from a rising edge on input 1 to the output's next 50 % crossing, the other inputs held non-controlling.
pub fn measure_tpd_wide(rig: &mut PinRig, names: &[String], w: &WidePins, kind: &str, vdd: f64, pull: bool) -> Option<f64> {
    let inputs = w.inputs.clone();
    let out = w.out;
    set_nodes(rig, names, &|k| if k == out { Some("y".to_string()) } else { inputs.iter().position(|&p| p == k).map(|i| format!("i{i}")) });
    let hold = if matches!(kind, "and" | "nand") { vdd } else { 0.0 };
    let mut src = vec![format!("VS vs 0 DC {vdd}"), if pull { "RL y vs 1k".to_string() } else { "RL y 0 1Meg".to_string() }, "CL y 0 1p".to_string(), format!("VI0 i0 0 PULSE(0 {vdd} 10n 0.5n 0.5n 200n 400n)")];
    for i in 1..w.inputs.len() {
        src.push(format!("VI{i} i{i} 0 DC {hold}"));
    }
    let p = rig.run("wide gate delay", &src, ".tran 0.2n 120n").ok()?;
    let (a, y) = (p.get("v(i0)")?, p.get("v(y)")?);
    let ta = cross_after(&p.x, a, 0.0, vdd)?;
    let tb = cross_after(&p.x, y, ta - 0.3e-9, vdd)?;
    let d = tb - ta;
    (d > 0.0 && d <= 200e-9).then_some(d)
}

/// The record of a verified wide gate: engine `gate` (any input count, family thresholds and drive, optional supply pins).
pub fn wide_record(job: &EquivJob, w: &WidePins, kind: &'static str, vdd: f64, family: &str, tpd: Option<f64>, od: bool) -> EquivOut {
    let n = w.inputs.len();
    let m = wide_size(n);
    let powered = w.vcc.is_some() && w.gnd.is_some();
    let variant = format!("{kind}{m}{}", if powered { "_p" } else { "" });
    let mut pins: Vec<usize> = (0..m).map(|i| w.inputs[if i < n { i } else { 0 }]).collect();
    pins.push(w.out);
    if powered {
        pins.push(w.vcc.unwrap());
        pins.push(w.gnd.unwrap());
    }
    let mut p = Map::new();
    p.insert("family".into(), json!(family));
    if !powered {
        p.insert("vcc".into(), json!(vdd));
    }
    if od {
        p.insert("od".into(), json!(1));
    }
    if let Some(d) = tpd {
        p.insert("tpd".into(), json!(sig(d)));
    }
    let what = format!("{}-input {}{} gate", n, kind.to_ascii_uppercase(), if od { " with an open-collector output" } else { "" });
    let detail = format!(
        "{what}: the vendor model's truth table ({} input combinations) was measured in ngspice at {} V and matches. Live block `gate` {variant}, family {family}{}, delay {}",
        wide_rows(n).len(),
        vdd,
        if m > n { format!(" ({} inputs of the {m}-input block repeat input 1)", m - n) } else { String::new() },
        match tpd {
            Some(d) => format!("{}s measured at 1 pF", eng(d).trim()),
            None => "the family's default".to_string(),
        }
    );
    let fam_default = bs_engine::devices::ext::common::Family::parse(family).map_or(10e-9, |f| f.tpd(vdd));
    let mut ht = HowText::new(format!("Measured on the vendor model at {vdd} V"));
    ht.figure(what);
    if powered {
        ht.figure("powered from the part's supply pins");
    }
    ht.figure(format!("truth table over {} input combinations", wide_rows(n).len()));
    match tpd {
        Some(d) => {
            ht.figure(format!("delay {} measured", ns_of(d)));
        },
        None => {
            ht.assumed(format!("delay {}", ns_of(fam_default)));
        }
    }
    if m > n {
        ht.not_modelled(format!("the {} extra input pins of the {m}-input gate", m - n));
    }
    EquivOut {
        id: job.id.clone(),
        mpn: job.mpn.clone(),
        kind: job.kind.clone(),
        status: "fit".into(),
        family: "gate".into(),
        equiv: Some(json!({ "type": "gate", "variant": variant, "p": p, "pins": pins })),
        err: 0.0,
        max: 0.0,
        band: (0.0, 0.0),
        how: ht.how(),
        detail,
        ..Default::default()
    }
}

// ---------------------------------------------------------------------------------------------- D flip-flops

/// What an extra control pin of a flip-flop or counter is, from its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ctl {
    /// asynchronous set / reset / clear
    Reset,
    /// parallel load, preset enable
    Load,
    /// count / clock enable
    Enable,
    /// data input of a counter's parallel load
    Data,
}

/// The base word of a control pin name and whether the name marks it active low (`CLRBAR`, `PRE_N`, `nCLR`, `~R`, `RN`).
fn ctl_word(name: &str) -> (String, bool) {
    let mut s = name.trim().to_ascii_uppercase().replace(['_', ' '], "");
    let mut low = false;
    if let Some(r) = s.strip_prefix('~') {
        s = r.to_string();
        low = true;
    }
    for suf in ["BAR"] {
        if s.len() > suf.len() && s.ends_with(suf) {
            s.truncate(s.len() - suf.len());
            low = true;
        }
    }
    // a trailing digit (unit number: 1CLR, CLR1, SD1) goes
    let s = s.trim_start_matches(|c: char| c.is_ascii_digit()).trim_end_matches(|c: char| c.is_ascii_digit()).to_string();
    const WORDS: &[&str] = &["PRE", "CLR", "R", "S", "SET", "RESET", "SD", "RD", "CD", "MR", "PR", "PRESET", "CLEAR", "RST", "SR", "CL", "LOAD", "LD", "PE", "PL", "ENP", "ENT", "CEP", "CET", "EN", "CE", "CTEN", "CLKEN", "G", "ENABLE", "P"];
    if !WORDS.contains(&s.as_str()) {
        // a leading N / trailing N or B marks active low (NCLR, CLRN, SETB)
        for pre in ["N"] {
            if let Some(r) = s.strip_prefix(pre) {
                if WORDS.contains(&r) {
                    return (r.to_string(), true);
                }
            }
        }
        for suf in ["N", "B"] {
            if let Some(r) = s.strip_suffix(suf) {
                if WORDS.contains(&r) {
                    return (r.to_string(), true);
                }
            }
        }
    }
    (s, low)
}

/// Kind of a control pin and the level that leaves it out of the way (the guess from its name), None for a name that is not a
/// control. An active-low reset / load idles high; an active-high one idles low; an enable idles at its enabling level.
pub fn ctl_kind(name: &str) -> Option<(Ctl, bool)> {
    let (w, low) = ctl_word(name);
    let k = match w.as_str() {
        "PRE" | "CLR" | "R" | "S" | "SET" | "RESET" | "SD" | "RD" | "CD" | "MR" | "PR" | "PRESET" | "CLEAR" | "RST" | "SR" | "CL" => Ctl::Reset,
        "LOAD" | "LD" | "PE" | "PL" => Ctl::Load,
        "ENP" | "ENT" | "CEP" | "CET" | "EN" | "CE" | "CTEN" | "CLKEN" | "ENABLE" | "G" => Ctl::Enable,
        _ => return None,
    };
    // idle level: reset / load idle opposite to their active level; an enable idles at its active level
    let idle = match k {
        Ctl::Enable => !low,
        _ => low,
    };
    Some((k, idle))
}

/// Pins of a D flip-flop unit.
#[derive(Clone, Debug, PartialEq)]
pub struct FfPins {
    pub d: usize,
    pub clk: usize,
    pub q: usize,
    pub qn: usize,
    /// asynchronous set / reset / enable pins and the level each is held at in the bench (the guess from the name)
    pub ctl: Vec<(usize, bool)>,
}

/// The pins of a single D flip-flop with both outputs: D, CLK, Q, QN (+ set / reset / enable controls, supply, ground).
pub fn ff_pins(names: &[String]) -> Option<FfPins> {
    let u: Vec<String> = names.iter().map(|n| n.trim().to_ascii_uppercase()).collect();
    let d = only_pin(&u, &["D", "DATA", "D1", "1D", "DIN"])?;
    let clk = only_pin(&u, &["CLK", "CP", "CK", "C", "CLOCK", "CLK1", "1CLK", "CP1", "1CP", "CKI", "CLKI"])?;
    let q = only_pin(&u, &["Q", "Q1", "1Q", "QO", "Q_O"])?;
    let qn = only_pin(&u, &["QN", "QBAR", "Q_N", "NQ", "Q1BAR", "1QBAR", "QB", "Q1N", "Q_BAR", "~Q", "QNOT", "Q1_N", "NQ1", "Q_B"])?;
    let mut ctl = vec![];
    for (k, n) in u.iter().enumerate() {
        if [d, clk, q, qn].contains(&k) || matches!(role(n), Role::Supply | Role::Ground) || is_nc_name(n) {
            continue;
        }
        let (_, idle) = ctl_kind(n)?;
        ctl.push((k, idle));
    }
    (ctl.len() <= 4).then_some(FfPins { d, clk, q, qn, ctl })
}

/// Result of the flip-flop bench: the clock-to-output delay and the levels the controls were held at.
#[derive(Clone, Debug)]
pub struct FfCheck {
    pub tpd: Option<f64>,
    pub held: Vec<(usize, bool)>,
}

/// The idle-level combinations of `k` controls to try, the guess first, then the ones that differ from it in the fewest pins.
pub fn level_combos(guess: &[bool], limit: usize) -> Vec<Vec<bool>> {
    let k = guess.len();
    let mut all: Vec<(u32, Vec<bool>)> = (0..1u32 << k).map(|m| (m.count_ones(), (0..k).map(|i| guess[i] != (m >> i & 1 == 1)).collect())).collect();
    all.sort_by_key(|a| a.0);
    all.into_iter().take(limit).map(|a| a.1).collect()
}

/// Run the flip-flop bench with the controls at `held`: 8 rising clock edges at 1 us spacing, data valid from 300 ns before each
/// edge to 30 ns after it and inverted from then on. A rising-edge D flip-flop shows the captured bit in both half periods after
/// the edge (a latch or a falling-edge part does not). Ok(None) when the behaviour does not match, Ok(Some) with the delay when it does.
fn ff_try(rig: &mut PinRig, names: &[String], f: &FfPins, vdd: f64, held: &[(usize, bool)]) -> Result<Option<Option<f64>>, NgFail> {
    let (d, clk, q, qn) = (f.d, f.clk, f.q, f.qn);
    set_nodes(rig, names, &|k| {
        if k == d {
            Some("d".into())
        } else if k == clk {
            Some("clk".into())
        } else if k == q {
            Some("q".into())
        } else if k == qn {
            Some("qn".into())
        } else {
            f.ctl.iter().position(|c| c.0 == k).map(|i| format!("c{i}"))
        }
    });
    const BITS: [bool; 8] = [true, false, false, true, true, false, true, false];
    let (per, setup) = (1e-6, 300e-9);
    let edge = |k: usize| setup + per * k as f64;
    let tr = 1e-9;
    let mut ck = vec![(0.0, 0.0)];
    let mut dv = vec![(0.0, if BITS[0] { vdd } else { 0.0 })];
    for k in 0..8 {
        let t = edge(k);
        ck.extend([(t, 0.0), (t + tr, vdd), (t + 0.5 * per, vdd), (t + 0.5 * per + tr, 0.0)]);
        let (cur, inv) = (if BITS[k] { vdd } else { 0.0 }, if BITS[k] { 0.0 } else { vdd });
        dv.extend([(t + 30e-9, cur), (t + 30e-9 + tr, inv)]);
        if k + 1 < 8 {
            let nx = if BITS[k + 1] { vdd } else { 0.0 };
            dv.extend([(edge(k + 1) - setup - tr, inv), (edge(k + 1) - setup, nx)]);
        }
    }
    let mut src = vec![format!("VS vs 0 DC {vdd}"), format!("VD d 0 {}", pwl(&dv)), format!("VK clk 0 {}", pwl(&ck)), "RQ q 0 1Meg".into(), "RQN qn 0 1Meg".into(), "CQ q 0 1p".into(), "CQN qn 0 1p".into()];
    for (i, &(_, lv)) in held.iter().enumerate() {
        src.push(format!("VC{i} c{i} 0 DC {}", if lv { vdd } else { 0.0 }));
    }
    let stop = edge(7) + per;
    let p = rig.run("d flip-flop", &src, &format!(".tran 1n {stop:e}"))?;
    let (vq, vqn) = match (p.get("v(q)"), p.get("v(qn)")) {
        (Some(a), Some(b)) => (a, b),
        _ => return Err(nofail("no v(q) / v(qn) in the transient")),
    };
    let mut delays = vec![];
    for k in 0..8 {
        let t = edge(k);
        for dt in [0.45 * per, 0.95 * per] {
            let (Some(a), Some(b)) = (at(&p.x, vq, t + dt), at(&p.x, vqn, t + dt)) else { return Ok(None) };
            let (Some(a), Some(b)) = (level(a, vdd), level(b, vdd)) else { return Ok(None) };
            if a != BITS[k] || b == a {
                if std::env::var_os("BSPICE_EQUIV_DEBUG").is_some() {
                    eprintln!("flip-flop bench: edge {k}: Q {a} QN {b} at {dt:e} s after the edge, wanted Q {}, controls {held:?}", BITS[k]);
                }
                return Ok(None);
            }
        }
        // a change of Q at this edge: the delay from the clock's 50 % point
        let before = at(&p.x, vq, t - 10e-9).and_then(|v| level(v, vdd));
        if k > 0 && before.is_some_and(|b| b != BITS[k]) {
            if let Some(tc) = cross_after(&p.x, vq, t, vdd) {
                delays.push(tc - (t + 0.5 * tr));
            }
        }
    }
    let tpd = median(&mut delays).filter(|&d| d > 0.0 && d <= 400e-9);
    Ok(Some(tpd))
}

/// Measure a D flip-flop; the controls are tried at their guessed idle levels first, then at the other combinations.
/// Ok(Err(why)) when no combination gives a rising-edge D flip-flop.
pub fn measure_dff(rig: &mut PinRig, names: &[String], f: &FfPins, vdd: f64) -> Result<Result<FfCheck, String>, NgFail> {
    let guess: Vec<bool> = f.ctl.iter().map(|c| c.1).collect();
    for combo in level_combos(&guess, 10) {
        let held: Vec<(usize, bool)> = f.ctl.iter().zip(&combo).map(|(c, &l)| (c.0, l)).collect();
        if let Some(tpd) = ff_try(rig, names, f, vdd, &held)? {
            return Ok(Ok(FfCheck { tpd, held }));
        }
    }
    Ok(Err("no setting of its set / reset pins makes it a rising-edge D flip-flop that holds the captured bit (the model is a latch, a falling-edge or a JK part, or Q / QN are not complementary)".into()))
}

pub fn dff_record(job: &EquivJob, f: &FfPins, c: &FfCheck, names: &[String], vdd: f64) -> EquivOut {
    let mut p = Map::new();
    p.insert("vdd".into(), json!(vdd));
    if let Some(d) = c.tpd {
        p.insert("tpd".into(), json!(sig(d)));
    }
    let held: Vec<String> = c.held.iter().map(|&(k, l)| format!("{} {}", names[k], if l { "high" } else { "low" })).collect();
    let detail = format!(
        "D flip-flop: the vendor model captures D on the rising clock edge and holds it (8 clock edges with the data inverted after each edge, Q and QN complementary) in ngspice at {} V{}. Live block `dff`, clock-to-output delay {}. {}",
        vdd,
        if held.is_empty() { String::new() } else { format!(" with {} held", held.join(", ")) },
        match c.tpd {
            Some(d) => format!("{}s measured at 1 pF", eng(d).trim()),
            None => "10 ns (default)".to_string(),
        },
        if f.ctl.is_empty() { "No asynchronous pins.".to_string() } else { format!("The live block has no {}: they do nothing there.", f.ctl.iter().map(|c| names[c.0].as_str()).collect::<Vec<_>>().join(" / ")) }
    );
    let mut ht = HowText::new(format!("Measured on the vendor model at {vdd} V"));
    ht.figure("D flip-flop, clocked on the rising edge");
    match c.tpd {
        Some(d) => {
            ht.figure(format!("clock-to-output delay {} measured", ns_of(d)));
        },
        None => {
            ht.assumed("delay 10 ns");
        }
    }
    if !f.ctl.is_empty() {
        ht.not_modelled("the asynchronous pins");
    }
    EquivOut {
        id: job.id.clone(),
        mpn: job.mpn.clone(),
        kind: job.kind.clone(),
        status: "fit".into(),
        family: "dff".into(),
        equiv: Some(json!({ "type": "dff", "p": p, "pins": [f.d, f.clk, f.q, f.qn] })),
        err: 0.0,
        max: 0.0,
        band: (0.0, 0.0),
        how: ht.how(),
        detail,
        ..Default::default()
    }
}

// ---------------------------------------------------------------------------------------------- 4-bit binary counters

/// Pins of a 4-bit counter.
#[derive(Clone, Debug, PartialEq)]
pub struct CntPins {
    pub clk: usize,
    /// outputs, least significant bit first
    pub q: [usize; 4],
    /// controls (clear, load, enables) with the guessed idle level and their kind
    pub ctl: Vec<(usize, bool, Ctl)>,
    /// parallel-load data inputs (held low)
    pub data: Vec<usize>,
    /// carry / terminal-count outputs (left open in the bench and in the live block)
    pub carry: Vec<usize>,
}

const CNT_OUTS: &[[&str; 4]] = &[["QA", "QB", "QC", "QD"], ["Q0", "Q1", "Q2", "Q3"], ["Q1", "Q2", "Q3", "Q4"], ["QA_O", "QB_O", "QC_O", "QD_O"]];
const CNT_DATA: &[[&str; 4]] = &[["A", "B", "C", "D"], ["P0", "P1", "P2", "P3"], ["D0", "D1", "D2", "D3"], ["A_I", "B_I", "C_I", "D_I"], ["P1", "P2", "P3", "P4"]];

/// The pins of a 4-bit counter: CLK, four outputs QA..QD / Q0..Q3 (+ clear, load, enables, parallel data, carry out, supply).
pub fn cnt_pins(names: &[String]) -> Option<CntPins> {
    let u: Vec<String> = names.iter().map(|n| n.trim().to_ascii_uppercase()).collect();
    let clk = only_pin(&u, &["CLK", "CP", "CK", "CLOCK", "CLK_I", "CLK1", "CPU"])?;
    let mut q = None;
    for set in CNT_OUTS {
        let m: Option<Vec<usize>> = set.iter().map(|n| only_pin(&u, &[n])).collect();
        if let Some(m) = m {
            q = Some([m[0], m[1], m[2], m[3]]);
            break;
        }
    }
    let q = q?;
    let qset: Vec<usize> = q.to_vec();
    let mut data = vec![];
    for set in CNT_DATA {
        let m: Option<Vec<usize>> = set.iter().map(|n| only_pin(&u, &[n])).collect();
        if let Some(m) = m {
            if m.iter().all(|k| !qset.contains(k) && *k != clk) {
                data = m;
                break;
            }
        }
    }
    let (mut ctl, mut carry) = (vec![], vec![]);
    for (k, n) in u.iter().enumerate() {
        if k == clk || qset.contains(&k) || data.contains(&k) || matches!(role(n), Role::Supply | Role::Ground) || is_nc_name(n) {
            continue;
        }
        let w = n.replace(['_', ' '], "");
        if ["RCO", "TC", "CO", "BO", "CARRY", "COUT", "RCOBAR", "TCBAR", "COBAR", "MAXMIN", "MAX/MIN", "RC"].contains(&w.as_str()) || (w.starts_with("RCO") && w.len() <= 6) {
            carry.push(k);
            continue;
        }
        let (kind, idle) = ctl_kind(n)?;
        ctl.push((k, idle, kind));
    }
    (ctl.len() <= 5 && carry.len() <= 2).then_some(CntPins { clk, q, ctl, data, carry })
}

/// Run the counter bench with the controls held at `held`: 22 clock periods of 1 us. A clear / reset pin is active until after the
/// second rising edge (a synchronous clear needs an edge), then released; the other controls stay idle. From the third edge on, after
/// every rising edge the count must be one more than before (mod 16) while the clock is high and must not change at the falling
/// edge. Ok(None) = behaviour does not match; Ok(Some(delay of Q0)).
fn cnt_try(rig: &mut PinRig, names: &[String], c: &CntPins, vdd: f64, held: &[bool]) -> Result<Option<Option<f64>>, NgFail> {
    let clk = c.clk;
    set_nodes(rig, names, &|k| {
        if k == clk {
            return Some("clk".into());
        }
        if let Some(i) = c.q.iter().position(|&p| p == k) {
            return Some(format!("q{i}"));
        }
        if c.data.contains(&k) {
            return Some(format!("dat{k}"));
        }
        if c.carry.contains(&k) {
            return Some(format!("co{k}"));
        }
        c.ctl.iter().position(|x| x.0 == k).map(|i| format!("c{i}"))
    });
    let (t0, per, n) = (300e-9, 1e-6, 22usize);
    let tr = 1e-9;
    let mut ck = vec![(0.0, 0.0)];
    for k in 0..n {
        let t = t0 + per * k as f64;
        ck.extend([(t, 0.0), (t + tr, vdd), (t + 0.5 * per, vdd), (t + 0.5 * per + tr, 0.0)]);
    }
    let mut src = vec![format!("VS vs 0 DC {vdd}"), format!("VK clk 0 {}", pwl(&ck))];
    for i in 0..4 {
        src.push(format!("RQ{i} q{i} 0 1Meg"));
        src.push(format!("CQ{i} q{i} 0 1p"));
    }
    for &k in &c.data {
        src.push(format!("VDT{k} dat{k} 0 DC 0"));
    }
    for &k in &c.carry {
        src.push(format!("RCO{k} co{k} 0 1Meg"));
    }
    // the clear is released 100 ns after the second rising edge's falling edge, well before the third rising edge
    let t_rel = t0 + per + 0.75 * per;
    for (i, x) in c.ctl.iter().enumerate() {
        let idle = held[i];
        if x.2 == Ctl::Reset {
            let (act, rest) = (if idle { 0.0 } else { vdd }, if idle { vdd } else { 0.0 });
            src.push(format!("VC{i} c{i} 0 {}", pwl(&[(0.0, act), (t_rel, act), (t_rel + tr, rest)])));
        } else {
            src.push(format!("VC{i} c{i} 0 DC {}", if idle { vdd } else { 0.0 }));
        }
    }
    let stop = t0 + per * n as f64;
    let p = rig.run("4-bit counter", &src, &format!(".tran 2n {stop:e}"))?;
    let qs: Vec<&Vec<f64>> = (0..4).filter_map(|i| p.get(&format!("v(q{i})"))).collect();
    if qs.len() != 4 {
        return Err(nofail("no v(q0..q3) in the transient"));
    }
    let read = |t: f64| -> Option<u32> {
        let mut v = 0;
        for (i, w) in qs.iter().enumerate() {
            if level(at(&p.x, w, t)?, vdd)? {
                v |= 1 << i;
            }
        }
        Some(v)
    };
    let has_reset = c.ctl.iter().any(|x| x.2 == Ctl::Reset);
    let mut delays = vec![];
    let first = 2;
    let t_first = t0 + per * first as f64;
    let Some(mut prev) = read(t_first - 10e-9) else { return Ok(None) };
    if has_reset && prev != 0 {
        if std::env::var_os("BSPICE_EQUIV_DEBUG").is_some() {
            eprintln!("counter bench: count {prev} after the clear, controls {held:?}");
        }
        return Ok(None);
    }
    for k in first..n {
        let t = t0 + per * k as f64;
        let (Some(a), Some(b)) = (read(t + 0.45 * per), read(t + per - 10e-9)) else { return Ok(None) };
        if (prev + 1) & 15 != a || a != b {
            if std::env::var_os("BSPICE_EQUIV_DEBUG").is_some() {
                eprintln!("counter bench: clock {k}: count before {prev}, after the edge {a}, before the next edge {b}, controls {held:?}");
            }
            return Ok(None);
        }
        prev = b;
        if let Some(tc) = cross_after(&p.x, qs[0], t, vdd) {
            delays.push(tc - (t + 0.5 * tr));
        }
    }
    Ok(Some(median(&mut delays).filter(|&d| d > 0.0 && d <= 400e-9)))
}

/// Result of the counter bench.
#[derive(Clone, Debug)]
pub struct CntCheck {
    pub tpd: Option<f64>,
    pub held: Vec<bool>,
}

/// Measure a 4-bit binary up counter on the rising clock edge. Ok(Err(why)) when no control setting gives one.
pub fn measure_counter(rig: &mut PinRig, names: &[String], c: &CntPins, vdd: f64) -> Result<Result<CntCheck, String>, NgFail> {
    let guess: Vec<bool> = c.ctl.iter().map(|x| x.1).collect();
    for held in level_combos(&guess, 10) {
        if let Some(tpd) = cnt_try(rig, names, c, vdd, &held)? {
            return Ok(Ok(CntCheck { tpd, held }));
        }
    }
    Ok(Err("no setting of its clear / load / enable pins makes it count up in binary (0 to 15) on the rising clock edge, 20 clocks (a decade, down, falling-edge or synchronous-load counter does not)".into()))
}

pub fn counter_record(job: &EquivJob, c: &CntPins, ck: &CntCheck, names: &[String], vdd: f64) -> EquivOut {
    let mut p = Map::new();
    p.insert("vdd".into(), json!(vdd));
    if let Some(d) = ck.tpd {
        p.insert("tpd".into(), json!(sig(d)));
    }
    let held: Vec<String> = c.ctl.iter().zip(&ck.held).map(|(x, &l)| format!("{} {}", names[x.0], if l { "high" } else { "low" })).collect();
    let skipped: Vec<&str> = c.ctl.iter().map(|x| names[x.0].as_str()).chain(c.carry.iter().map(|&k| names[k].as_str())).collect();
    let detail = format!(
        "4-bit binary counter: the vendor model counts 0 to 15 on the rising clock edge (20 clocks, count unchanged at the falling edge) in ngspice at {} V{}. Live block `counter4`, clock-to-Q0 delay {}. {}",
        vdd,
        if held.is_empty() { String::new() } else { format!(" with {} held", held.join(", ")) },
        match ck.tpd {
            Some(d) => format!("{}s measured at 1 pF", eng(d).trim()),
            None => "10 ns (default)".to_string(),
        },
        if skipped.is_empty() { String::new() } else { format!("The live block has no {}: they do nothing there.", skipped.join(" / ")) }
    );
    let mut ht = HowText::new(format!("Measured on the vendor model at {vdd} V"));
    ht.figure("4-bit binary counter");
    ht.figure("counts 0 to 15 on the rising clock edge");
    match ck.tpd {
        Some(d) => {
            ht.figure(format!("clock-to-output delay {} measured", ns_of(d)));
        },
        None => {
            ht.assumed("delay 10 ns");
        }
    }
    if !skipped.is_empty() {
        ht.not_modelled(format!("the {} pins outside the live view", skipped.join(" and ")));
    }
    EquivOut {
        id: job.id.clone(),
        mpn: job.mpn.clone(),
        kind: job.kind.clone(),
        status: "fit".into(),
        family: "counter4".into(),
        equiv: Some(json!({ "type": "counter4", "p": p, "pins": [c.clk, c.q[0], c.q[1], c.q[2], c.q[3]] })),
        err: 0.0,
        max: 0.0,
        band: (0.0, 0.0),
        how: ht.how(),
        detail,
        ..Default::default()
    }
}

// ---------------------------------------------------------------------------------------------- tri-state buffers

/// Pins of a one-channel tri-state buffer: input, active-low enable, output, optional supply / ground.
#[derive(Clone, Debug, PartialEq)]
pub struct TriPins {
    pub a: usize,
    pub oe: usize,
    pub out: usize,
    pub vcc: Option<usize>,
    pub gnd: Option<usize>,
    /// pins of the subcircuit
    pub npins: usize,
}

/// The pins of a single tri-state buffer / inverter channel: A (IN), OE / OEZ / OEBAR / EN ..., Y (OUT) + supply and ground.
pub fn tri_pins(names: &[String]) -> Option<TriPins> {
    let u: Vec<String> = names.iter().map(|n| n.trim().to_ascii_uppercase()).collect();
    let a = only_pin(&u, &["A", "IN", "I", "A1", "1A", "D", "INPUT"])?;
    let out = only_pin(&u, &["Y", "OUT", "O", "Y1", "1Y", "Z", "OUTPUT", "B"])?;
    let oe = only_pin(&u, &["OEZ", "OE", "OEBAR", "OEB", "NOE", "EN", "ENABLE", "OE_N", "OEN", "OE1", "1OE", "G", "GBAR", "ENBAR", "OEBAR1", "1OEBAR"])?;
    if [a, out, oe].iter().collect::<std::collections::HashSet<_>>().len() != 3 {
        return None;
    }
    let rest_ok = (0..u.len()).all(|k| k == a || k == out || k == oe || matches!(role(&u[k]), Role::Supply | Role::Ground) || is_nc_name(&u[k]));
    let (vcc, gnd) = supply_pins(names);
    rest_ok.then_some(TriPins { a, out, oe, vcc, gnd, npins: names.len() })
}

/// What an output does against a pull-down and a pull-up of 10 kOhm: it keeps its level against both (driven), or it follows the
/// pull (high-impedance; a weak internal pull-down is tolerated as long as the pull-up wins).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Out3 {
    High,
    Low,
    Hiz,
    Other,
}

/// Classify an output from its voltage with a 10 kOhm pull-down and with a 10 kOhm pull-up.
pub fn out3(v_dn: f64, v_up: f64, vdd: f64) -> Out3 {
    if v_dn > 0.7 * vdd && v_up > 0.7 * vdd {
        Out3::High
    } else if v_dn < 0.3 * vdd && v_up < 0.3 * vdd {
        Out3::Low
    } else if v_dn < 0.3 * vdd && v_up > 0.7 * vdd {
        Out3::Hiz
    } else {
        Out3::Other
    }
}

/// Measure a tri-state channel at each enable level and each input level, with the output pulled down and up through 10 kOhm.
/// Ok(Ok((inverting, active high))) when one enable level drives the output as `A` or `not A` and the other releases it.
pub fn measure_tri(rig: &mut PinRig, names: &[String], t: &TriPins, vdd: f64) -> Result<Result<(bool, bool), String>, NgFail> {
    let (a, oe, out) = (t.a, t.oe, t.out);
    set_nodes(rig, names, &|k| if k == a { Some("a".into()) } else if k == oe { Some("oe".into()) } else if k == out { Some("y".into()) } else { None });
    let mut res = [[Out3::Other; 2]; 2];
    for (e, row) in res.iter_mut().enumerate() {
        for (i, cell) in row.iter_mut().enumerate() {
            let mut v = [0.0f64; 2];
            for (n, pull) in ["RM y 0 10k", "RM y vs 10k"].into_iter().enumerate() {
                let src = vec![format!("VS vs 0 DC {vdd}"), format!("VA a 0 DC {}", if i == 1 { vdd } else { 0.0 }), format!("VE oe 0 DC {}", if e == 1 { vdd } else { 0.0 }), pull.to_string()];
                let p = rig.run("tri-state", &src, ".op")?;
                v[n] = p.get("v(y)").and_then(|x| x.first().copied()).ok_or_else(|| nofail("no v(y) in the operating point"))?;
            }
            *cell = out3(v[0], v[1], vdd);
        }
    }
    let driven = |c: &[Out3; 2]| matches!((c[0], c[1]), (Out3::Low, Out3::High) | (Out3::High, Out3::Low));
    let hiz = |c: &[Out3; 2]| c.iter().all(|&o| o == Out3::Hiz);
    if driven(&res[0]) && hiz(&res[1]) {
        Ok(Ok((res[0][0] == Out3::High, false)))
    } else if driven(&res[1]) && hiz(&res[0]) {
        Ok(Ok((res[1][0] == Out3::High, true)))
    } else {
        Ok(Err(format!("no enable level drives the output as the input or its inverse with the other releasing it (enable low: {:?}, enable high: {:?}, each for the input low and high)", res[0], res[1])))
    }
}

/// The record of a tri-state channel. The engine's tri-state block has an active-low enable: a part enabled by a high level
/// gets an inverter without delay in front of it.
pub fn tri_record(job: &EquivJob, t: &TriPins, inverting: bool, active_high: bool, vdd: f64, family: &str) -> EquivOut {
    let powered = t.vcc.is_some() && t.gnd.is_some();
    let variant = format!("{}{}", if inverting { "tri_inv" } else { "tri_buf" }, if powered { "_p" } else { "" });
    let mut pins = vec![t.a, t.oe, t.out];
    if powered {
        pins.push(t.vcc.unwrap());
        pins.push(t.gnd.unwrap());
    }
    let mut p = Map::new();
    p.insert("family".into(), json!(family));
    if !powered {
        p.insert("vcc".into(), json!(vdd));
    }
    let detail = format!(
        "tri-state {}: the vendor model drives the output as {} when the enable pin is {} and leaves it high-impedance when it is {} (measured in ngspice at {} V with a 10 kOhm load to mid-supply). Live block `gate` {variant}, family {family}, the family's default delay",
        if inverting { "inverter" } else { "buffer" },
        if inverting { "the inverse of the input" } else { "the input" },
        if active_high { "high" } else { "low" },
        if active_high { "low" } else { "high" },
        vdd
    );
    let fam_default = bs_engine::devices::ext::common::Family::parse(family).map_or(10e-9, |f| f.tpd(vdd));
    let mut ht = HowText::new(format!("Measured on the vendor model at {vdd} V"));
    ht.figure(format!("tri-state {}", if inverting { "inverter" } else { "buffer" }));
    ht.figure(format!(
        "drives the output as {} while the enable is {} and releases it when {}",
        if inverting { "the inverse of the input" } else { "the input" },
        if active_high { "high" } else { "low" },
        if active_high { "low" } else { "high" }
    ));
    ht.assumed(format!("delay {}", ns_of(fam_default)));
    EquivOut {
        id: job.id.clone(),
        mpn: job.mpn.clone(),
        kind: job.kind.clone(),
        status: "fit".into(),
        family: "gate".into(),
        equiv: Some(if active_high { enable_inverted(&variant, &p, &pins, t, powered) } else { json!({ "type": "gate", "variant": variant, "p": p, "pins": pins }) }),
        err: 0.0,
        max: 0.0,
        band: (0.0, 0.0),
        how: ht.how(),
        detail,
        ..Default::default()
    }
}

/// The tri-state block with an inverter between the part's enable pin and its own: two units and one internal node.
fn enable_inverted(variant: &str, p: &Map<String, Value>, pins: &[usize], t: &TriPins, powered: bool) -> Value {
    // the first internal node follows the box's pins
    let node = t.npins;
    let mut ip = p.clone();
    ip.insert("tpd".into(), json!(0));
    let mut inv = vec![t.oe, node];
    if powered {
        inv.extend([t.vcc.unwrap(), t.gnd.unwrap()]);
    }
    let mut own = pins.to_vec();
    own[1] = node;
    json!({ "type": "multi", "p": {}, "nodes": 1, "units": [
        { "type": "gate", "variant": if powered { "inv_p" } else { "inv" }, "p": ip, "pins": inv },
        { "type": "gate", "variant": variant, "p": p, "pins": own }
    ] })
}

// ------------------------------------------------------------------------------------------------------ generic N-port

/// Supply voltage to bias a part with, from its name or its pin names (5 V unless it says 3.3 / 12 ...).
fn test_supply(mpn: &str, names: &[String]) -> f64 {
    let m = mpn.to_ascii_uppercase();
    if m.contains("3V3") || m.contains("3.3") || m.contains("-33") || m.contains("LV") {
        return 3.3;
    }
    if names.iter().any(|n| n.to_ascii_uppercase().contains("3V3")) {
        return 3.3;
    }
    5.0
}

/// Measure the loading of a part at 5 V (or 3.3 V): supply current and input conductances.
pub fn measure_nport(job: &EquivJob, rig: &mut PinRig, names: &[String]) -> Result<EquivOut, NgFail> {
    let roles: Vec<Role> = names.iter().map(|n| role(n)).collect();
    let vs = test_supply(&job.mpn, names);
    let supplies: Vec<usize> = (0..names.len()).filter(|&k| roles[k] == Role::Supply).collect();
    let grounds: Vec<usize> = (0..names.len()).filter(|&k| roles[k] == Role::Ground).collect();
    let gnd_pin = grounds.first().copied();
    let mut src = vec![];
    for k in 0..names.len() {
        rig.nodes[k] = match roles[k] {
            Role::Ground => "0".into(),
            Role::Supply => {
                src.push(format!("VS{k} n{k} 0 DC {vs}"));
                format!("n{k}")
            }
            _ => {
                // through 100 Ohm: a pin that is an output (an ideal source in the model) must not meet a second ideal source
                src.push(format!("VN{k} s{k} 0 DC {}", vs / 2.0));
                src.push(format!("RN{k} s{k} n{k} {SERIES_R}"));
                format!("n{k}")
            }
        };
    }
    let p = rig.run("nport op", &src, ".op")?;
    let cur = |p: &Plot, name: &str| p.get(&format!("i({name})")).and_then(|v| v.first().copied());
    let mut branches: BTreeMap<String, f64> = BTreeMap::new();
    let mut iq_total = 0.0;
    for &k in &supplies {
        // a source delivering current has a negative branch current
        let iq = -cur(&p, &format!("vs{k}")).ok_or_else(|| nofail("no supply current in the operating point"))?;
        if iq.is_finite() && iq > 1e-9 {
            let g = (iq / vs).min(1.0);
            let key = match gnd_pin {
                Some(gp) => format!("g{k}_{gp}"),
                None => format!("g{k}_n"),
            };
            *branches.entry(key).or_insert(0.0) += g;
            iq_total += iq;
        }
    }
    // input conductances: slope of the pin current for +-0.1 V around the bias
    let mut inputs = 0;
    let mut others = 0;
    if names.len() <= 40 {
        for k in 0..names.len() {
            if matches!(roles[k], Role::Ground | Role::Supply) {
                continue;
            }
            let mid = vs / 2.0;
            let r = rig.run("nport input", &src, &format!(".dc VN{k} {} {} 0.1", mid - 0.1, mid + 0.1));
            let r = match r {
                Ok(r) => r,
                Err(f) if f.fatal => return Err(f),
                Err(_) => {
                    others += 1;
                    continue;
                }
            };
            let Some(i) = r.get(&format!("i(vn{k})")) else { continue };
            if i.len() < 3 {
                continue;
            }
            let gs = -(i[i.len() - 1] - i[0]) / 0.2;
            // conductance of the pin itself: the source sees it behind the series resistor
            let g = if gs < 0.0 { f64::NAN } else if gs * SERIES_R < 0.99 { gs / (1.0 - gs * SERIES_R) } else { f64::INFINITY };
            if g.is_finite() && g <= INPUT_G_MAX {
                let key = match gnd_pin {
                    Some(gp) => format!("g{k}_{gp}"),
                    None => format!("g{k}_n"),
                };
                // below 1 pS an input is open; a negative slope (an output sourcing into the bias) is not an input
                if g >= 1e-12 {
                    branches.insert(key, g);
                    inputs += 1;
                } else {
                    inputs += 1;
                }
            } else {
                others += 1;
            }
        }
    }
    let p: BTreeMap<String, f64> = branches.into_iter().map(|(k, v)| (k, sig(v))).collect();
    // the short user text says what loads the pins and that the function is not modelled; the measured details
    // (supply pins, half-supply bias, family reasons) stay in `detail`
    let mut user = HowText::new(format!("Measured on the vendor model at {vs} V"));
    user.figure(format!("supply current {}", user_amp(iq_total)));
    if supplies.len() > 1 {
        user.figure(format!("over {} supply pins", supplies.len()));
    }
    user.figure(format!("{} high-impedance input{} loaded", inputs, if inputs == 1 { "" } else { "s" }));
    user.figure(format!("{} pin{} left open", others, if others == 1 { "" } else { "s" }));
    user.not_modelled("the part's function");
    let how = user.how();
    let detail = format!(
        "generic loading model measured at {} V with the inputs at half supply: supply current {}A{}, {} high-impedance input{} loaded, {} pin{} left open. It does not compute the part's function",
        vs,
        eng(iq_total),
        if supplies.len() > 1 { format!(" over {} supply pins", supplies.len()) } else { String::new() },
        inputs,
        if inputs == 1 { "" } else { "s" },
        others,
        if others == 1 { "" } else { "s" }
    );
    Ok(EquivOut {
        id: job.id.clone(),
        mpn: job.mpn.clone(),
        kind: job.kind.clone(),
        status: "fit".into(),
        family: "nport".into(),
        equiv: Some(json!({ "type": "nport", "p": p })),
        err: 0.0,
        max: 0.0,
        band: (0.0, 0.0),
        how,
        detail,
        ..Default::default()
    })
}

// -------------------------------------------------------------------------------------------------- user text

/// Longest text the live view shows for a record (`how`); the full text of a record is `detail`.
pub const HOW_MAX: usize = 240;
/// Most key figures the short `how` lists; every other figure stays in `detail`.
pub const HOW_FIGURES: usize = 5;

/// The sentence a user reads for a live-view stand-in (`how`), built from four parts: the source of the values, the
/// key figures a user knows, the figures assumed where the source gives none, and what is not modelled.
///
/// `how` is short (at most [`HOW_MAX`] characters), concise and direct, and reads in this order: `Built from the
/// datasheet, p. 1 and 5. Threshold 1.8 V, hysteresis 50 mV, delay 17 ns. Assumed: quiescent current 50 uA, rise
/// time 1 ms. Not modelled: current limit 1 A.` The long text (rows, limits, residuals, pin maps) is the record's
/// `detail`, which the live view does not show. Every family builds its `how` with this one helper so they read
/// alike; [`how_problems`] checks a text against the rule.
#[derive(Clone, Debug, Default)]
pub struct HowText {
    /// Where the values come from, without the final period: `Built from the datasheet, p. 1 and 5` or
    /// `Built from the part number`; [`HowText::datasheet`] builds it for a datasheet record.
    pub source: String,
    /// Key figures a user knows (`threshold 1.8 V`, `hysteresis 50 mV`, `delay 17 ns`); at most [`HOW_FIGURES`]
    /// are shown and only as many as keep the text within [`HOW_MAX`] characters.
    pub figures: Vec<String>,
    /// Figures assumed because the source gives none (`quiescent current 50 uA`, `rise time 1 ms`).
    pub assumed: Vec<String>,
    /// What the stand-in leaves out (`current limit 1 A`).
    pub not_modelled: Vec<String>,
}

impl HowText {
    /// A text around a free source phrase (`Built from the part number`, `Measured on the vendor model`).
    pub fn new(source: impl Into<String>) -> HowText {
        HowText { source: source.into(), ..Default::default() }
    }

    /// A datasheet record: `Built from the datasheet, p. 1 and 5`. The document name (no folder, no `.md` or `.pdf`) is put
    /// before `datasheet` only when the document is not the part's own (`Built from the LM5100A datasheet, p. 3`).
    pub fn datasheet(mpn: &str, doc: &str, pages: &[u32]) -> HowText {
        let stem = doc.rsplit(['/', '\\']).next().unwrap_or(doc);
        let stem = stem.strip_suffix(".md").or_else(|| stem.strip_suffix(".pdf")).unwrap_or(stem);
        let own = key(mpn).starts_with(&key(stem)) || key(stem).starts_with(&key(mpn));
        let mut s = if own { "Built from the datasheet".to_string() } else { format!("Built from the {stem} datasheet") };
        if !pages.is_empty() {
            s.push_str(", p. ");
            s.push_str(&page_text(pages));
        }
        HowText::new(s)
    }

    /// Add a key figure (`threshold 1.8 V`).
    pub fn figure(&mut self, s: impl Into<String>) -> &mut Self {
        self.figures.push(s.into());
        self
    }
    /// Add an assumed figure (`quiescent current 50 uA`).
    pub fn assumed(&mut self, s: impl Into<String>) -> &mut Self {
        self.assumed.push(s.into());
        self
    }
    /// Add what is not modelled (`current limit 1 A`).
    pub fn not_modelled(&mut self, s: impl Into<String>) -> &mut Self {
        self.not_modelled.push(s.into());
        self
    }

    /// The short user text: source, up to [`HOW_FIGURES`] key figures, `Assumed: ...`, `Not modelled: ...`, at most
    /// [`HOW_MAX`] characters. When the text would be longer, trailing parts are left out of `how` (they stay in
    /// `detail`): first the last not-modelled item, then the last assumed figure, then the last key figure.
    pub fn how(&self) -> String {
        let mut figures: Vec<&str> = self.figures.iter().map(String::as_str).take(HOW_FIGURES).collect();
        let mut assumed: Vec<&str> = self.assumed.iter().map(String::as_str).collect();
        let mut not_modelled: Vec<&str> = self.not_modelled.iter().map(String::as_str).collect();
        loop {
            let text = render_how(&self.source, &figures, &assumed, &not_modelled);
            if text.chars().count() <= HOW_MAX {
                return text;
            }
            if not_modelled.pop().is_some() {
                continue;
            }
            if assumed.pop().is_some() {
                continue;
            }
            if figures.pop().is_some() {
                continue;
            }
            return text.chars().take(HOW_MAX).collect();
        }
    }
}

fn render_how(source: &str, figures: &[&str], assumed: &[&str], not_modelled: &[&str]) -> String {
    let mut s = String::new();
    let src = source.trim().trim_end_matches('.');
    if !src.is_empty() {
        s.push_str(src);
        s.push('.');
    }
    if !figures.is_empty() {
        if !s.is_empty() {
            s.push(' ');
        }
        let mut items: Vec<String> = figures.iter().map(|f| f.trim().trim_end_matches('.').to_string()).collect();
        if let Some(first) = items.first_mut() {
            if let Some(c) = first.chars().next() {
                if c.is_ascii_lowercase() {
                    let mut up = c.to_ascii_uppercase().to_string();
                    up.push_str(&first[c.len_utf8()..]);
                    *first = up;
                }
            }
        }
        s.push_str(&items.join(", "));
        s.push('.');
    }
    if !assumed.is_empty() {
        if !s.is_empty() {
            s.push(' ');
        }
        s.push_str("Assumed: ");
        s.push_str(&assumed.iter().map(|x| x.trim().trim_end_matches('.')).collect::<Vec<_>>().join(", "));
        s.push('.');
    }
    if !not_modelled.is_empty() {
        if !s.is_empty() {
            s.push(' ');
        }
        s.push_str("Not modelled: ");
        s.push_str(&not_modelled.iter().map(|x| x.trim().trim_end_matches('.')).collect::<Vec<_>>().join(", "));
        s.push('.');
    }
    s
}

/// A current for the short user text: mA from 1 mA, uA from 1 uA, nA below (`1.9 mA`, `180 uA`, `420 nA`, `0 A`).
fn user_amp(a: f64) -> String {
    if a == 0.0 {
        return "0 A".to_string();
    }
    let x = a.abs();
    if x >= 1e-3 {
        format!("{} mA", trim_num(a * 1e3))
    } else if x >= 1e-6 {
        format!("{} uA", trim_num(a * 1e6))
    } else {
        format!("{} nA", trim_num(a * 1e9))
    }
}

/// Three significant digits, trailing zeros trimmed (`26.9`, `180`, `1.38`).
fn trim_num(x: f64) -> String {
    let s = if x.abs() >= 100.0 {
        format!("{x:.1}")
    } else if x.abs() >= 10.0 {
        format!("{x:.1}")
    } else if x.abs() >= 1.0 {
        format!("{x:.2}")
    } else {
        format!("{x:.2}")
    };
    let t = s.trim_end_matches('0').trim_end_matches('.');
    if t.is_empty() || t == "-" {
        "0".to_string()
    } else {
        t.to_string()
    }
}

/// A document or part key for the own-document test: letters and digits only, upper case.
fn key(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_uppercase()).collect()
}

/// `p. 1 and 5`, `p. 1, 3 and 6`, `p. 2-5` from a page list.
fn page_text(pages: &[u32]) -> String {
    let mut p: Vec<u32> = pages.to_vec();
    p.sort_unstable();
    p.dedup();
    let mut items: Vec<String> = Vec::new();
    let mut i = 0;
    while i < p.len() {
        let mut j = i;
        while j + 1 < p.len() && p[j + 1] == p[j] + 1 {
            j += 1;
        }
        if j > i {
            items.push(format!("{}-{}", p[i], p[j]));
        } else {
            items.push(p[i].to_string());
        }
        i = j + 1;
    }
    match items.len() {
        0 => String::new(),
        1 => items[0].clone(),
        2 => format!("{} and {}", items[0], items[1]),
        n => format!("{}, {} and {}", items[..n - 2].join(", "), items[n - 2], items[n - 1]),
    }
}

/// Parameter names an engine record carries (the `equiv.p` keys); a user text names the figure in words
/// (`threshold`, `quiescent current`, `current limit`), never by its engine name.
const CODE_WORDS: &[&str] = &[
    "vth", "vhys", "vto", "tpd", "vdo", "vset", "vref", "vout", "ilim", "iq", "psrr_db", "rout", "lnr", "qod", "ron",
    "vbr", "vclamp", "ipp", "cj0", "ciss", "crss", "coss", "vsd", "gm", "kp", "rd", "vrr", "vf", "vdd_uvlo", "vdd_hys",
    "vdd_off", "vb_uvlo", "src_a", "snk_a", "t_rise", "t_flt", "vin_nom", "k_ilim", "r_ilim", "slew_on", "rdis",
    "deadtime", "bodydiode", "opendrain", "activehigh", "leak_na",
];

/// The user-text rule for `how`: at most [`HOW_MAX`] characters, concise and direct; no "md", "block", "residual",
/// "facts", "usable typical" or "default", no file name with `.md`, no item or role name ("V5", "V10", "BRIEF",
/// "reviewer"), no brackets, no semicolons, no `=`, and no engine parameter name (`vth`, `k_ilim`, a `CODE_WORDS`
/// entry or a lower-case snake_case name). Pin names (`IN_B`, `OUT_S`) and datasheet labels (`PSRR`) are not
/// parameter names. One sentence per problem; empty when the text follows the rule.
pub fn how_problems(how: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let n = how.chars().count();
    if n == 0 {
        out.push("empty".into());
    }
    if n > HOW_MAX {
        out.push(format!("{n} characters, at most {HOW_MAX}"));
    }
    let low = how.to_ascii_lowercase();
    if low.contains(".md") {
        out.push("a .md file name".into());
    }
    if low.contains("usable typical") {
        out.push("\"usable typical\"".into());
    }
    for w in ["block", "residual", "facts", "default"] {
        if low.split(|c: char| !c.is_ascii_alphanumeric()).any(|t| t == w || t == format!("{w}s")) {
            out.push(format!("\"{w}\""));
        }
    }
    for tok in how.split(|c: char| !c.is_ascii_alphanumeric() && c != '_') {
        if tok.is_empty() {
            continue;
        }
        let t = tok.to_ascii_lowercase();
        if t == "md" {
            out.push("\"md\"".into());
        }
        if ["v5", "v10", "v130", "brief", "reviewer"].contains(&t.as_str()) {
            out.push(format!("item or role name \"{t}\""));
        }
        // engine parameter names are lower case (`vth`, `k_ilim`); an upper-case name with an underscore is a pin
        if CODE_WORDS.contains(&t.as_str()) || (tok.contains('_') && tok == t) {
            out.push(format!("parameter name \"{t}\""));
        }
    }
    for c in ['[', ']', '(', ')', '{', '}', ';', '='] {
        if how.contains(c) {
            out.push(format!("bracket or punctuation '{c}'"));
        }
    }
    out.sort();
    out.dedup();
    out
}

mod accurate;
mod builtin;
pub mod caps;
mod caps_merge;
mod comb;
mod compset;
mod detector;
mod drive;
mod digital_net;
mod encrypted;
mod family;
pub mod hsctl;
mod igbt;
mod magnetics;
mod mos_pair;
pub mod network;
mod fda;
mod gainamp;
mod netprep;
mod opamp;
pub mod openpins;
pub mod switcher;
pub mod driver;
pub mod linear;
pub mod proof;
mod regulators;
mod reg;
mod seq;
mod supply;
mod switch;
#[cfg(test)]
mod retext;
mod thyristor;
mod timer;

pub use family::{within, DatasheetFamily, Family};

// ------------------------------------------------------------------------------------------------------ entry

/// True when the live engine already gives the part an equivalent from its pin names (`auto_equiv`: gate drivers,
/// phototransistor optocouplers, triacs, SCRs, fixed regulators, current-sense amplifiers): no stored record is needed.
pub fn engine_covers(mpn: &str, pins: &[String]) -> bool {
    if pins.iter().any(|n| n.contains(':') || n.contains(char::is_whitespace)) {
        return false;
    }
    let mut p = serde_json::Map::new();
    p.insert("pinout".into(), Value::from(pins.iter().map(|n| format!("{n}:l")).collect::<Vec<_>>().join(" ")));
    p.insert("model".into(), Value::from(mpn));
    let part = bs_engine::Part { id: "U1".into(), kind: "subckt".into(), variant: None, pins: vec![[0, 0]; pins.len()], nets: (1..=pins.len()).collect(), p };
    bs_engine::devices::subckt::auto_equiv(&part).is_some()
}

/// The sequential bench (`seq.rs`) for every reading of the pin names (JK, D flip-flop, latch). Ok(None) with `why` set when none fits.
fn try_seq(job: &EquivJob, rig: &mut PinRig, names: &[String], vdd: f64, fam: &str, why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
    let (vcc, gnd) = supply_pins(names);
    for sp in seq::seq_pins(names) {
        rig.nodes = vec!["0".into(); names.len()];
        match seq::measure_seq(rig, names, &sp, vdd) {
            Ok(Ok(c)) => return Ok(Some(seq::seq_record(job, &sp, &c, names, vdd, fam, vcc, gnd))),
            Ok(Err(m)) => *why = Some(format!("seq-mismatch: {m}")),
            Err(e) => {
                if e.fatal || rig.dead {
                    return Err(e);
                }
                *why = Some(format!("seq-run: {}", e.message.chars().take(160).collect::<String>()));
            }
        }
    }
    Ok(None)
}

/// The counter / shift-register bench (`reg.rs`) for every reading of the pin names. Ok(None) with `why` set when none fits.
fn try_reg(job: &EquivJob, rig: &mut PinRig, names: &[String], vdd: f64, fam: &str, why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
    let (vcc, gnd) = supply_pins(names);
    for rp in reg::reg_pins(names) {
        rig.nodes = vec!["0".into(); names.len()];
        match reg::measure_reg(rig, names, &rp, vdd) {
            Ok(Ok(c)) => return Ok(Some(reg::reg_record(job, &rp, &c, names, vdd, fam, vcc, gnd))),
            Ok(Err(m)) => *why = Some(format!("counter-mismatch: {m}")),
            Err(e) => {
                if e.fatal || rig.dead {
                    return Err(e);
                }
                *why = Some(format!("counter-run: {}", e.message.chars().take(160).collect::<String>()));
            }
        }
    }
    Ok(None)
}

/// Whether the file path or the part number says IGBT (the three-pin test is run on those only).
fn igbt_hint(job: &EquivJob) -> bool {
    let path = job.path.to_string_lossy().to_ascii_uppercase();
    let m = job.mpn.to_ascii_uppercase();
    // the makers' IGBT series: Infineon, onsemi (Fairchild), ST, IXYS, Motorola
    let prefix = ["IRG", "AUIRG", "IKW", "IKP", "IKX", "IKB", "IKD", "IGP", "IGW", "IGB", "IHW", "SGX", "SGP", "SGW", "SGB", "STGW", "STGP", "HGT", "FGH", "FGA", "FGD", "FGP", "ISL9V", "NGTB", "NGTG", "IXG", "MGW", "MGP"];
    path.contains("IGBT") || path.contains("/GT/") || m.contains("IGBT") || prefix.iter().any(|p| m.starts_with(p)) || m.contains("GT60") || m.contains("GT40") || m.contains("GT30")
}

/// Which family a catalog entry goes to first, from its mpn and pin names.
pub fn classify(mpn: &str, pins: &[String]) -> &'static str {
    if mos_nodes(pins).is_some() {
        "mos"
    } else if gate_of(mpn, pins).is_some() {
        "logic"
    } else if wide_pins(pins).is_some() {
        "wide"
    } else if ff_pins(pins).is_some() {
        "dff"
    } else if !seq::seq_pins(pins).is_empty() {
        "seq"
    } else if cnt_pins(pins).is_some() {
        "counter"
    } else if !reg::reg_pins(pins).is_empty() {
        "reg"
    } else if tri_pins(pins).is_some() {
        "tri"
    } else {
        "nport"
    }
}

/// Every live-view family, in the order they are tried for one model: the family the pin names and part number name
/// (`classify`), then the vendor network for every model whose elements translate (the old placeholders), then
/// the IGBT and measured truth-table families, then the generic N-port fallback (`measure`).
///
/// The dedicated blocks win their own domain (a power MOSFET keeps its fitting, a gate / flip-flop / counter keeps
/// its block with its measured timing); the vendor network runs for every kind that no template fitted, before the
/// IGBT and truth-table families and the N-port placeholder. New families are added in the
/// list before the network when their item owns its cohort (op-amps, regulators), or after it when they are
/// fallbacks.
///
/// A new family is one line in this list: `&<file>::<Name>Family,` (its own file under `equiv_multi/`).
pub fn families() -> &'static [&'static dyn Family] {
    static FAMILIES: &[&dyn Family] = &[
        &builtin::MosFamily,
        &mos_pair::MosPairFamily,
        &builtin::LogicFamily,
        &builtin::WideFamily,
        &builtin::DffFamily,
        &builtin::SeqFamily,
        &builtin::CounterFamily,
        &builtin::RegFamily,
        &builtin::TriFamily,
        &magnetics::MagneticsFamily,
        &regulators::RegulatorFamily,
        &switch::SwitchFamily,
        &detector::DetectorFamily,
        &builtin::CombFamily,
        &thyristor::ThyristorFamily,
        &timer::TimerFamily,
        // before the op-amps: the follower probes can stop ngspice on a differential amplifier (ADA4938)
        &fda::FdaFamily,
        &opamp::OpampFamily,
        &compset::CompSetFamily,
        &gainamp::GainAmpFamily,
        &builtin::NetworkFamily,
        &hsctl::HsCtlFamily,
        &builtin::IgbtFamily,
        &crate::equiv::terminals::ThermalDiodeFamily,
        &mos_pair::NumberedMosPairFamily,
        &accurate::AccurateFamily,
    ];
    FAMILIES
}

/// What trying the families on one model gave: the first fit within its limit (if any), the fits that missed their
/// limit (kept as candidates for `models generic`), and the last reason a family gave for not fitting.
#[derive(Clone, Debug, Default)]
pub struct FamilyTrial {
    pub chosen: Option<EquivOut>,
    pub over: Vec<EquivOut>,
    pub why: Option<String>,
}

/// A network whose switches remember their state (a flip-flop, latch or timer built from `SW` cards with VH), compared at
/// rest only: the bench of a block, with its clocks or its astable, says more about such a part.
fn only_at_rest(o: &EquivOut) -> bool {
    let holds = |u: &Value| u["type"] == "vswitch" && u["p"]["hold"].as_f64() == Some(1.0);
    o.equiv.as_ref().and_then(|e| e["units"].as_array()).is_some_and(|us| us.iter().any(holds)) && !o.how.contains("input pulse check")
}

/// Try each family in [`families`] that applies to the part, in order; stop at the first fit within its limit.
/// A fit over its limit is kept in `over` and the next family is tried. `Err` is an ngspice failure that ends the part.
/// A block fit of a family that yields to the exact network ([`Family::yields_to_network`]) is replaced by the vendor's
/// own network when that fits too, unless the block was proven on clocks and the network only at rest ([`only_at_rest`]).
/// The network comes second, so a bench of it that stops ngspice costs nothing, and it ends inside the time of the job
/// ([`inside_the_job`]): TLC555X, its timer fit within 0.03 %, was lost to 28 slow pin pairs of its network.
/// A family that asks for the converted text ([`Family::retries_converted`]) does not end this reading: the families
/// after it are tried on this text first, and its error is returned only when none of them fits.
pub fn try_families(job: &EquivJob, rig: &mut PinRig, names: &[String], skip: &[String]) -> Result<FamilyTrial, NgFail> {
    try_families_but(skip, job, rig, names)
}

/// Every family but the vendor's own network and those in `skip`, for a part whose network has to pass a circuit of the
/// part's kind ([`proof::circuit_of`]).
pub fn try_own_families(job: &EquivJob, rig: &mut PinRig, names: &[String], skip: &[String]) -> Result<FamilyTrial, NgFail> {
    try_families_but(&[skip, &["network".to_string()]].concat(), job, rig, names)
}

/// Every family but the vendor's own network and those in `skip`: the retry of a part whose network check stopped ngspice,
/// which ended the part before the families after it had their turn and dropped what the families before it had measured.
pub fn try_blocks(job: &EquivJob, rig: &mut PinRig, names: &[String], skip: &[String]) -> Result<FamilyTrial, NgFail> {
    rig.gentle = true;
    let skip = [skip, &["network".to_string()]].concat();
    try_families_but(&skip, &EquivJob { mode: "multi".into(), ..job.clone() }, rig, names)
}

fn try_families_but(skip: &[String], job: &EquivJob, rig: &mut PinRig, names: &[String]) -> Result<FamilyTrial, NgFail> {
    let skipped = |f: &str| skip.iter().any(|s| s == f);
    let mut why: Option<String> = None;
    let mut over: Vec<EquivOut> = vec![];
    let mut retry: Option<NgFail> = None;
    let debug = std::env::var_os("BSPICE_EQUIV_DEBUG").is_some();
    for f in families() {
        if skipped(f.name()) || !f.applies(job, names) {
            continue;
        }
        let dead_before = rig.dead;
        let t0 = std::time::Instant::now();
        let r = f.fit(job, rig, names, &mut why);
        if debug {
            let what = match &r {
                Ok(Some(o)) => format!("err {:.4} limit {} over {}: {}", o.err, o.limit, o.over_limit, o.how),
                Ok(None) => format!("no fit: {}", why.as_deref().unwrap_or("-")),
                Err(e) => format!("{}: {}", e.kind, e.message),
            };
            eprintln!("equiv {}: family {} ({:?}, {} ms) {what}", job.mpn, f.name(), rig.mode, t0.elapsed().as_millis());
        }
        let fit = match r {
            Err(e) if f.retries_converted() && !e.fatal && !rig.dead => {
                retry = Some(e);
                continue;
            }
            Err(mut e) => {
                // name the family that ended this reading: a retry of the part leaves it out and tries the next
                if !e.message.starts_with(&format!("{}: ", f.name())) {
                    e.message = format!("{}: {}", f.name(), e.message);
                }
                return Err(e);
            }
            r => r?,
        };
        if rig.dead && !dead_before && !matches!(&fit, Some(o) if within(o)) {
            // the family's own bench left ngspice dead (a timeout) but the family answered: no later family can
            // run in this worker. Name it so the retry skips it and the vendor's own network fits on a healthy
            // engine (OPA818, LMH6552: the op-amp family times out, the network after it fits)
            return Err(NgFail { kind: "run", message: format!("{}: a bench timed out and left ngspice dead", f.name()), deck_line: None, lines: vec![], fatal: true });
        }
        match fit {
            // A family that keeps its over-limit fits (the truth table: the function is right and the delay is over)
            // runs as the block over its limit instead of falling to the N-port placeholder.
            Some(o) if within(&o) || f.keeps_over_limit() => {
                // the exact network already is this fit when the fitting family is the network itself: no second bench
                let exact = if f.yields_to_network() && f.name() != "network" && !skipped("network") { inside_the_job(|| builtin::NetworkFamily.fit(job, rig, names, &mut None)).ok().flatten().filter(|n| within(n) && !only_at_rest(n)) } else { None };
                return Ok(FamilyTrial { chosen: Some(exact.unwrap_or(o)), over, why });
            }
            Some(o) => over.push(o),
            None => {}
        }
    }
    if let Some(e) = retry {
        return Err(e);
    }
    Ok(FamilyTrial { chosen: None, over, why })
}

/// Whether the op-amp family fits both halves of a dual by its pin names.
pub fn two_amplifiers(pins: &[String]) -> bool {
    opamp::two_channels(pins).is_some()
}

/// The vendor's own network only: on the converted text of a part whose raw text has elements the network cannot read,
/// and on the retry of a part whose ngspice died in the bench of another family.
pub fn try_network_only(job: &EquivJob, rig: &mut PinRig, names: &[String]) -> Result<FamilyTrial, NgFail> {
    let mut why: Option<String> = None;
    let mut t = FamilyTrial::default();
    match builtin::NetworkFamily.fit(job, rig, names, &mut why)? {
        Some(o) if within(&o) => t.chosen = Some(o),
        Some(o) => t.over.push(o),
        None => {}
    }
    t.why = why;
    Ok(t)
}

/// The flip-flop, counter and shift register families only. A deck with tri-state outputs runs its converted text, and
/// these benches cannot follow the converted text of every register (74HC595, 74HC4094): the raw text still proves them,
/// because the engine unit has to match it on every clock slot.
pub fn try_registers(job: &EquivJob, rig: &mut PinRig, names: &[String]) -> Result<Option<EquivOut>, NgFail> {
    for f in families().iter().filter(|f| matches!(f.name(), "dff" | "seq" | "counter" | "reg")) {
        if !f.applies(job, names) {
            continue;
        }
        if let Some(o) = f.fit(job, rig, names, &mut None)?.filter(within) {
            return Ok(Some(o));
        }
    }
    Ok(None)
}

/// Families that build a live-view record for a Cadence-encrypted model from datasheet values already on this machine.
/// They never open or run the encrypted vendor file.
pub fn datasheet_families() -> &'static [&'static dyn DatasheetFamily] {
    // unit tests of the automatic run register a stand-in family for one test id prefix (`generic.rs` tests)
    #[cfg(test)]
    static FAMILIES: &[&dyn DatasheetFamily] = &[&encrypted::EncryptedFamily, &datasheet_test::TestDatasheet];
    #[cfg(not(test))]
    static FAMILIES: &[&dyn DatasheetFamily] = &[&encrypted::EncryptedFamily];
    FAMILIES
}

#[cfg(test)]
mod datasheet_test {
    use crate::equiv::{EquivJob, EquivOut};
    use crate::equiv_multi::DatasheetFamily;
    use serde_json::json;

    /// A stand-in for the unit test of the datasheet stage: only the id prefix `datasheet-test:` gets a record.
    pub struct TestDatasheet;

    impl DatasheetFamily for TestDatasheet {
        fn name(&self) -> &'static str {
            "datasheet-test"
        }

        fn fit(&self, job: &EquivJob, _pins: &[String]) -> Option<EquivOut> {
            if !job.id.starts_with("datasheet-test:") {
                return None;
            }
            Some(EquivOut {
                id: job.id.clone(),
                mpn: job.mpn.clone(),
                kind: job.kind.clone(),
                status: "fit".into(),
                family: "datasheet-test".into(),
                equiv: Some(json!({ "type": "gate", "variant": "lut2x1", "p": {} })),
                err: 0.02,
                limit: 0.05,
                over_limit: false,
                built_from_datasheet: true,
                class: Some("functional".into()),
                how: "built from the datasheet test values".into(),
                ..Default::default()
            })
        }
    }
}

/// Try the datasheet families on an encrypted entry; `None` when none has a record for the part.
pub fn try_encrypted(job: &EquivJob, pins: &[String]) -> Option<EquivOut> {
    for f in datasheet_families() {
        if let Some(o) = f.fit(job, pins) {
            return Some(o);
        }
    }
    None
}

/// The generic N-port fallback of every family: the loading model; the families' last reason goes into `detail`
/// (it is diagnostic text: brackets and colons do not belong in the short `how` a user reads).
pub fn nport_fallback(job: &EquivJob, rig: &mut PinRig, names: &[String], why: Option<String>) -> Result<EquivOut, NgFail> {
    rig.nodes = vec!["0".into(); names.len()];
    let mut o = measure_nport(job, rig, names)?;
    if let Some(w) = why {
        o.detail = format!("{}, no specific model ({w})", o.detail);
    }
    Ok(o)
}

/// Try the model families (`Family::serves_models`: `.model` cards and accurate-only entries fitted from measured
/// curves) in registry order. The automatic run calls this in its accurate-only stage with `job.mode == "accurate"`
/// and a rig whose deck is the vendor `.model` card; `models equiv --family multi` never calls it.
pub fn try_model_families(job: &EquivJob, rig: &mut PinRig, names: &[String]) -> Result<FamilyTrial, NgFail> {
    let mut why: Option<String> = None;
    let mut over: Vec<EquivOut> = vec![];
    for f in families() {
        if !f.serves_models() || !f.applies(job, names) {
            continue;
        }
        match f.fit(job, rig, names, &mut why)? {
            Some(o) if within(&o) => return Ok(FamilyTrial { chosen: Some(o), over, why }),
            Some(o) => over.push(o),
            None => {}
        }
    }
    Ok(FamilyTrial { chosen: None, over, why })
}

/// Measure one multi-pin subcircuit in `rig` (the rig's nodes are one per pin; they are set here): the first family
/// within its limit, else an over-limit network record kept flagged (never turned into an N-port placeholder), else the
/// generic N-port with the reasons the families gave.
pub fn measure(job: &EquivJob, rig: &mut PinRig, names: &[String]) -> Result<EquivOut, NgFail> {
    let mut t = try_families(job, rig, names, &[])?;
    if let Some(o) = t.chosen {
        return Ok(o);
    }
    // the translated network is a real candidate that missed its limit (the powered check, the pair sweep or the live
    // budget): keep the record, flagged over_limit with its reason in `how`, so it is never silently accepted nor hidden
    if let Some(i) = t.over.iter().position(|o| o.family == "network") {
        let mut o = t.over.remove(i);
        o.over_limit = true;
        return Ok(o);
    }
    nport_fallback(job, rig, names, t.why)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ngspice's adaptive source stepping has no end at a jump of the vendor model (LMT70); a retry takes a fixed number of steps.
    #[test]
    fn a_retry_runs_with_a_fixed_number_of_source_steps() {
        assert!(bench_options(true).iter().all(|o| o.contains("srcsteps=10") && o.contains("reltol=1e-3")));
        assert!(bench_options(false).iter().all(|o| !o.contains("srcsteps")));
    }

    fn names(s: &str) -> Vec<String> {
        s.split_whitespace().map(|x| x.to_string()).collect()
    }

    #[test]
    fn level_one_curves_give_back_their_parameters() {
        // vto 3 V, kp 20 A/V², lambda 0.02, rd 5 mohm: a 60 V part
        let (vto, kp, lam, rd) = (3.0, 20.0, 0.02, 0.005);
        let tr: Vec<(f64, f64)> = (0..=120).map(|k| k as f64 * 0.1).map(|v| (v, mos1_id_rd(v, 0.1, vto, kp, lam, rd))).collect();
        let mut curves = vec![Curve { fixed: 0.1, transfer: true, pts: tr, weight: 1.5 }];
        for vg in [3.5, 4.5, 8.0] {
            let pts: Vec<(f64, f64)> = (0..=100).map(|k| k as f64 * 0.1).map(|v| (v, mos1_id_rd(vg, v, vto, kp, lam, rd))).collect();
            curves.push(Curve { fixed: vg, transfer: false, pts, weight: 0.7 });
        }
        let f = fit_mos(&curves).expect("fit");
        assert!((f.vto - 3.0).abs() < 0.05, "vto {}", f.vto);
        assert!((f.kp / 20.0 - 1.0).abs() < 0.05, "kp {}", f.kp);
        assert!((f.lambda / 0.02 - 1.0).abs() < 0.25, "lambda {}", f.lambda);
        assert!((f.rd / 0.005 - 1.0).abs() < 0.15, "rd {}", f.rd);
        assert!(f.rms < 0.01 && f.rds_err < 0.01, "{f:?}");
    }

    #[test]
    fn a_velocity_saturated_curve_is_fitted_with_an_error_not_refused() {
        // Id linear in Vgs above threshold (short-channel power MOSFET): level 1 is a square law
        let vendor = |vgs: f64, vds: f64| -> f64 {
            let i = (30.0 * (vgs - 3.0)).max(0.0);
            i * (vds / (vds + 1.0)).min(1.0)
        };
        let tr: Vec<(f64, f64)> = (0..=100).map(|k| k as f64 * 0.1).map(|v| (v, vendor(v, 0.1))).collect();
        let mut curves = vec![Curve { fixed: 0.1, transfer: true, pts: tr, weight: 1.5 }];
        for vg in [4.0, 6.0, 10.0] {
            curves.push(Curve { fixed: vg, transfer: false, pts: (0..=100).map(|k| k as f64 * 0.1).map(|v| (v, vendor(vg, v))).collect(), weight: 0.7 });
        }
        let f = fit_mos(&curves).expect("fit");
        assert!(f.rms > 0.02 && f.rms < 0.9, "rms {}", f.rms);
    }

    #[test]
    fn pin_names_give_the_roles() {
        assert_eq!(role("DRAIN"), Role::Drain);
        assert_eq!(role("source_k"), Role::SourceAlias);
        assert_eq!(role("Tj"), Role::Thermal);
        assert_eq!(role("AGND"), Role::Ground);
        assert_eq!(role("VCC"), Role::Supply);
        assert_eq!(role("OEZ"), Role::Other);
        // drain gate source + Kelvin + two thermal pins: a MOSFET; a D G S S1 S2 TJ TC part too
        assert!(mos_nodes(&names("drain gate source source_k Tj Tcase")).is_some());
        let (nodes, d, g, s, th) = mos_nodes(&names("D G S1 S2 TJ TC")).unwrap();
        assert_eq!((d, g, s, th), (0, 1, 2, true));
        assert_eq!(nodes, ["d", "g", "0", "0", "t", "t"]);
        // an extra pin of unknown meaning keeps it out
        assert!(mos_nodes(&names("drain gate source EN")).is_none());
        assert_eq!(classify("IPB100N06", &names("drain gate source Tj Tcase")), "mos");
        assert_eq!(classify("SN74AC08", &names("Y A B VCC AGND")), "logic");
        assert_eq!(classify("LM358", &names("IN+ IN- OUT V+ V-")), "nport");
    }

    #[test]
    fn gate_functions_come_from_the_part_name_and_the_pins() {
        let g = |m: &str, p: &str| gate_of(m, &names(p));
        assert_eq!(g("SN74AC00", "Y A B VCC AGND").unwrap(), Gate { kind: "nand", inputs: 2, vdd: 5.0, buffer: false });
        assert_eq!(g("SN74AC04", "Y A VCC AGND").unwrap().kind, "not");
        assert_eq!(g("CD74HC86", "Y A B VCC AGND").unwrap().kind, "xor");
        assert_eq!(g("74LVC1G08", "A B Y VCC GND").unwrap().vdd, 3.3);
        assert_eq!(g("5402", "IN1 IN2 OUT").unwrap().kind, "nor");
        assert_eq!(g("54L00", "A B Y").unwrap().kind, "nand");
        assert_eq!(g("74HC00A", "A1 B1 Y1").unwrap().kind, "nand");
        assert_eq!(g("74AC244", "Y A OEZ VCC AGND"), None, "tri-state buffers are not plain gates");
        assert_eq!(g("74AC10", "Y A B C VCC AGND"), None, "three inputs: no engine block");
        assert_eq!(g("SN74AC07", "Y A VCC AGND").unwrap(), Gate { kind: "and", inputs: 1, vdd: 5.0, buffer: true });
        assert_eq!(g("AND2", "A B Y VDD VSS").unwrap().kind, "and");
        // the function field is the digits after the family letters
        assert_eq!(function_code("SN74ALVC08"), Some((8, 3.3)));
        assert_eq!(function_code("LM358"), None);
        // pins: two inputs then the output
        assert_eq!(gate_pins(&names("Y A B VCC AGND"), 2), Some(vec![1, 2, 0]));
        assert_eq!(gate_pins(&names("1A 1B 1Y"), 2), Some(vec![0, 1, 2]));
        assert!(gate_out("xor", true, false) && !gate_out("nand", true, true) && gate_out("nor", false, false));
        // a gate without supply pins keeps the fixed-supply `logic` block; a buffer takes its one input on both pins
        let job = EquivJob { id: "x".into(), mpn: "SN74AC07".into(), kind: "logic".into(), path: Default::default(), line: 0, native_only: false, mode: "multi".into() };
        let plain = names("Y A");
        let o = gate_record(&job, &g("SN74AC07", "Y A").unwrap(), &[1, 0], None, &plain);
        let e = o.equiv.unwrap();
        assert_eq!(e["pins"], json!([1, 1, 0]));
        assert_eq!(e["type"], json!("and"));
        // a gate with supply pins runs as the powered `gate` variant: its threshold and output follow the supply pins
        // of the circuit (the pins are mapped by name, never by position)
        let sup = names("Y A VCC AGND");
        let o = gate_record(&job, &g("SN74AC07", "Y A VCC AGND").unwrap(), &[1, 0], Some(4e-9), &sup);
        let e = o.equiv.unwrap();
        assert_eq!(e["type"], json!("gate"));
        assert_eq!(e["variant"], json!("buf_p"));
        assert_eq!(e["pins"], json!([1, 0, 2, 3]));
        assert_eq!(e["p"]["family"], json!("ahc"));
        assert_eq!(e["p"]["tpd"], json!(4e-9));
        assert!(o.how.contains("VCC and AGND") && o.how.contains("follow the supply") && how_problems(&o.how).is_empty(), "{} | {:?}", o.how, how_problems(&o.how));
        // a 7414 / 74132 function is a Schmitt-trigger gate (hysteresis at the family threshold); an AUP part is 1.8 V
        // low-voltage CMOS like AUC, and its supply pins land on the power pins of the block
        let job14 = EquivJob { mpn: "SN74AHC1G14".into(), ..job.clone() };
        let n14 = names("Y A VCC AGND");
        let o = gate_record(&job14, &g("SN74AHC1G14", "Y A VCC AGND").unwrap(), &[1, 0], Some(3.9e-9), &n14);
        let e = o.equiv.unwrap();
        assert_eq!(e["variant"], json!("inv_p"));
        assert_eq!(e["pins"], json!([1, 0, 2, 3]));
        assert_eq!(e["p"]["schmitt"], json!(1));
        assert_eq!(function_code("SN74AUP1G00"), Some((0, 1.8)));
        assert_eq!(logic_family("SN74AUP1G00"), ("lvc", 1.8));
        let job00 = EquivJob { mpn: "SN74AUP1G00".into(), ..job.clone() };
        let n00 = names("Y A B VCC AGND");
        let o = gate_record(&job00, &g("SN74AUP1G00", "Y A B VCC AGND").unwrap(), &[1, 2, 0], Some(6e-9), &n00);
        let e = o.equiv.unwrap();
        assert_eq!(e["variant"], json!("nand2_p"));
        assert_eq!(e["pins"], json!([1, 2, 0, 3, 4]));
        assert_eq!(e["p"]["family"], json!("lvc"));
        assert!(e["p"].get("schmitt").is_none());
    }

    /// The detail of a powered gate names the threshold text with the optional Schmitt clause inside the same
    /// parenthesis, then the supply range in the right order (`2.0 V to 5.5 V`, never `to  V`): the Schmitt sentence
    /// appears only for a Schmitt-trigger gate (7414 / 74132), and the range is the family's own.
    #[test]
    fn a_powered_gate_detail_names_its_threshold_and_supply_range() {
        let g = |m: &str, p: &str| gate_of(m, &names(p));
        let job = EquivJob { id: "x".into(), mpn: "SN74AC07".into(), kind: "logic".into(), path: Default::default(), line: 0, native_only: false, mode: "multi".into() };
        let sup = names("Y A VCC AGND");
        // non-Schmitt gate, family ahc: no hysteresis sentence; threshold and range in order
        let o = gate_record(&job, &g("SN74AC07", "Y A VCC AGND").unwrap(), &[1, 0], Some(4e-9), &sup);
        assert!(!o.detail.contains("Schmitt-trigger"), "non-Schmitt detail: {}", o.detail);
        assert!(o.detail.contains("(half of VCC, the family input levels are 0.3 / 0.7 of VCC) and its output levels follow the supply in the circuit (supply range 2.0 V to 5.5 V); delay 4 ns measured at 1 pF (family default 5 n)"), "{}", o.detail);
        assert!(!o.detail.contains("to  V") && !o.detail.contains("V)4") && o.detail.contains("VCC) and its output levels"), "{}", o.detail);
        // Schmitt-trigger gate (7414): the hysteresis clause sits inside the threshold parenthesis, before the range
        let job14 = EquivJob { mpn: "SN74AHC1G14".into(), ..job.clone() };
        let n14 = names("Y A VCC AGND");
        let o = gate_record(&job14, &g("SN74AHC1G14", "Y A VCC AGND").unwrap(), &[1, 0], Some(4.078e-9), &n14);
        assert!(o.detail.contains("(half of VCC, the family input levels are 0.3 / 0.7 of VCC; the Schmitt-trigger input adds 15 % of VCC of hysteresis) and its output levels follow the supply in the circuit (supply range 2.0 V to 5.5 V)"), "{}", o.detail);
        assert!(o.how.contains("hysteresis 15 % of VCC"), "{}", o.how);
        // family lvc: 1.65 V to 5.5 V, no hysteresis sentence
        let job00 = EquivJob { mpn: "SN74AUP1G00".into(), ..job.clone() };
        let n00 = names("Y A B VCC AGND");
        let o = gate_record(&job00, &g("SN74AUP1G00", "Y A B VCC AGND").unwrap(), &[1, 2, 0], Some(6e-9), &n00);
        assert!(!o.detail.contains("Schmitt-trigger"), "{}", o.detail);
        assert!(o.detail.contains("(half of VCC below 2.7 V and TTL 1.4 V above) and its output levels follow the supply in the circuit (supply range 1.65 V to 5.5 V)"), "{}", o.detail);
        assert!(o.how.contains("output levels follow the supply from 1.65 V to 5.5 V"), "{}", o.how);
        // family ls: TTL levels and 4.75 V to 5.25 V
        let jobls = EquivJob { mpn: "SN74LS00".into(), ..job.clone() };
        let nls = names("Y A B VCC GND");
        let o = gate_record(&jobls, &g("SN74LS00", "Y A B VCC GND").unwrap(), &[1, 2, 0], Some(9e-9), &nls);
        assert!(!o.detail.contains("Schmitt-trigger"), "{}", o.detail);
        assert!(o.detail.contains("(TTL 1.4 V, the family input levels are 0.8 / 2 V) and its output levels follow the supply in the circuit (supply range 4.75 V to 5.25 V)"), "{}", o.detail);
    }

    /// The record a MOSFET fit produces is accepted by the live engine, and the engine's drain current at Vgs = 10 V,
    /// Vds = 0.1 V and at 5 V / 4 V (saturation) is the one of the level-1 equations the fit used.
    #[test]
    fn a_mosfet_record_runs_in_the_engine_with_the_fitted_currents() {
        let (vto, kp, lam, rd) = (3.0, 20.0, 0.02, 0.005);
        let tr: Vec<(f64, f64)> = (0..=120).map(|k| k as f64 * 0.1).map(|v| (v, mos1_id_rd(v, 0.1, vto, kp, lam, rd))).collect();
        let mut curves = vec![Curve { fixed: 0.1, transfer: true, pts: tr, weight: 1.5 }];
        for vg in [3.5, 4.5, 8.0] {
            curves.push(Curve { fixed: vg, transfer: false, pts: (0..=100).map(|k| k as f64 * 0.1).map(|v| (v, mos1_id_rd(vg, v, vto, kp, lam, rd))).collect(), weight: 0.7 });
        }
        let f = fit_mos(&curves).unwrap();
        let data = MosData { vds_cap: 24.0, ciss: 2.1e-9, crss: 1e-10, coss: 5e-10, vf: Some((0.72, 1.0)), vf10: Some(0.8), ..Default::default() };
        let job = EquivJob { id: "x".into(), mpn: "MYFET".into(), kind: "other".into(), path: Default::default(), line: 0, native_only: false, mode: "multi".into() };
        let o = mos_record(&job, &data, &f, [0, 1, 2]).unwrap();
        let e = o.equiv.clone().unwrap();
        for (vgs, vds) in [(10.0, 0.1), (5.0, 4.0)] {
            let doc = json!({ "bsc": 1, "name": "t", "parts": [
                { "id": "V1", "type": "vdc", "pins": [[0, 0], [0, 4]], "p": { "v": vgs } },
                { "id": "V2", "type": "vdc", "pins": [[8, 0], [0, 4]], "p": { "v": vds } },
                { "id": "U1", "type": "subckt", "pins": [[8, 0], [0, 0], [0, 4]], "p": { "model": "MYFET", "modelId": "x", "pinout": "drain:t gate:l source:b",
                  "equiv": { "type": e["type"], "variant": e["variant"], "p": e["p"], "pins": e["pins"], "approx": true, "how": o.how } } },
                { "id": "G", "type": "gnd", "pins": [[0, 4]] }], "wires": [], "labels": [] });
            let c = bs_engine::load(&doc.to_string()).unwrap_or_else(|d| panic!("{:?}", d.iter().map(|d| d.message.clone()).collect::<Vec<_>>()));
            assert!(!c.diags.iter().any(|d| d.severity == bs_engine::Severity::Error), "{:#?}", c.diags);
            let op = bs_engine::analysis::op(&c).unwrap();
            let k = op.part_ids.iter().position(|i| i == "U1").unwrap();
            let want = mos1_id_rd(vgs, vds, f.vto, f.kp, f.lambda, f.rd);
            let got = op.pin_i[k][0];
            assert!((got / want - 1.0).abs() < 0.03, "Vgs {vgs} Vds {vds}: engine {got} A, level-1 {want} A");
        }
    }

    /// Coss of a record in the live engine at 1 MHz: the current out of gate and source, joined, while the drain moves
    /// around `vds`. The resistor that reads it is a thousandth of the impedance of `near`.
    fn coss_in_the_engine(e: &Value, vds: f64, near: f64) -> f64 {
        let w = 2.0 * std::f64::consts::PI * 1e6;
        let r = 1e-3 / (w * near);
        let doc = json!({ "bsc": 1, "name": "t", "parts": [
            { "id": "VS", "type": "vdc", "pins": [[8, 0], [0, 8]], "p": { "v": vds } },
            { "id": "RS", "type": "res", "pins": [[0, 4], [0, 8]], "p": { "r": r } },
            { "id": "U1", "type": "subckt", "pins": [[8, 0], [0, 4], [0, 4]], "p": { "model": "MYFET", "modelId": "x", "pinout": "drain:t gate:l source:b", "equiv": e } },
            { "id": "G", "type": "gnd", "pins": [[0, 8]] }], "wires": [], "labels": [{ "name": "s", "at": [0, 4] }] });
        let c = bs_engine::load(&doc.to_string()).unwrap_or_else(|d| panic!("{:?}", d.iter().map(|d| d.message.clone()).collect::<Vec<_>>()));
        let a = bs_engine::analysis::ac(&c, "VS", 1e6, 1.1e6, 10).unwrap();
        let db = a.series.iter().find(|s| s.name.eq_ignore_ascii_case("V(s)")).unwrap().mag_db[0];
        10f64.powf(db / 20.0) / (w * r)
    }

    /// `cbd` is the junction capacitance at 0 V. The record held Coss less Crss at the drain voltage of the bench there, and
    /// the engine divided it once more: 172 pF for 500 pF at 24 V.
    #[test]
    fn a_mosfet_record_has_its_output_capacitance_at_the_drain_voltage_of_the_bench() {
        let job = EquivJob { id: "x".into(), mpn: "MYFET".into(), kind: "other".into(), path: Default::default(), line: 0, native_only: false, mode: "multi".into() };
        let f = MosFit { vto: 3.0, kp: 20.0, lambda: 0.02, rd: 0.005, rms: 0.0, worst: 0.0, rds_err: 0.0, rds_vendor: 0.01, rds_model: 0.01, vgs_on: 10.0 };
        let mut bad = vec![];
        for pchannel in [false, true] {
            for vds_cap in [4.0, 24.0, 30.0] {
                let data = MosData { pchannel, vds_cap, ciss: 2.1e-9, crss: 1e-10, coss: 5e-10, vf: Some((0.72, 1.0)), ..Default::default() };
                let e = mos_record_any(&job, &data, &f, [0, 1, 2]);
                let got = coss_in_the_engine(e.equiv.as_ref().unwrap(), if pchannel { -vds_cap } else { vds_cap }, data.coss);
                if (got / data.coss - 1.0).abs() >= 0.05 {
                    bad.push(format!("p {pchannel}, {vds_cap} V: {:.0} pF for {:.0} pF", got * 1e12, data.coss * 1e12));
                }
                assert!(e.how.contains("Cds 400 pF"), "{}", e.how);
            }
        }
        assert!(bad.is_empty(), "{bad:?}");
    }

    /// Every multi-pin record of a finished run (`BSPICE_EQUIV_DIR=<model-equiv folder> cargo test -p bs-models --lib
    /// multi_records_load -- --ignored`) builds in the live engine with every pin on a 1 Mohm resistor to ground and the
    /// first pin at 1 V, and solves an operating point without errors.
    #[test]
    #[ignore]
    fn multi_records_load_in_the_engine() {
        let Some(dir) = std::env::var_os("BSPICE_EQUIV_DIR") else { return };
        let all = crate::equiv::load_previous(std::path::Path::new(&dir));
        let (mut n, mut bad) = (0, vec![]);
        for o in all.values().filter(|o| o.status == "fit" && matches!(o.family.as_str(), "nmos" | "pmos" | "not" | "and" | "or" | "nand" | "nor" | "xor" | "nport" | "gate" | "dff" | "counter4" | "seq")) {
            let e = o.equiv.as_ref().unwrap();
            let mut npins = e.get("pins").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_u64()).max().map_or(0, |m| m as usize + 1)).unwrap_or(0);
            if let Some(us) = e.get("units").and_then(|v| v.as_array()) {
                for u in us {
                    npins = npins.max(u.get("pins").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_u64()).max().map_or(0, |m| m as usize + 1)).unwrap_or(0));
                }
            }
            if let Some(pm) = e["p"].as_object() {
                for k in pm.keys() {
                    if let Some(r) = k.strip_prefix('g') {
                        for part in r.split('_') {
                            if let Ok(i) = part.parse::<usize>() {
                                npins = npins.max(i + 1);
                            }
                        }
                    }
                }
            }
            let npins = npins.max(3);
            let mut parts = vec![json!({ "id": "G", "type": "gnd", "pins": [[0, 4]] }), json!({ "id": "V1", "type": "vdc", "pins": [[0, 0], [0, 4]], "p": { "v": 1 } })];
            let pinout: Vec<String> = (0..npins).map(|i| format!("P{i}:l")).collect();
            let pins: Vec<Value> = (0..npins).map(|i| if i == 0 { json!([0, 0]) } else { json!([8 * i as i32, 0]) }).collect();
            for i in 1..npins {
                parts.push(json!({ "id": format!("R{i}"), "type": "res", "pins": [[8 * i as i32, 0], [0, 4]], "p": { "r": 1e6 } }));
            }
            parts.push(json!({ "id": "U1", "type": "subckt", "pins": pins, "p": { "model": "X", "modelId": "x", "pinout": pinout.join(" "), "equiv": { "type": e["type"], "variant": e.get("variant").cloned().unwrap_or(Value::Null), "p": e["p"], "pins": e.get("pins").cloned().unwrap_or(Value::Null), "units": e.get("units").cloned().unwrap_or(Value::Null), "approx": true, "how": o.how } } }));
            let mut part_obj = parts.pop().unwrap();
            if part_obj["p"]["equiv"]["variant"].is_null() {
                part_obj["p"]["equiv"].as_object_mut().unwrap().remove("variant");
            }
            if part_obj["p"]["equiv"]["pins"].is_null() {
                part_obj["p"]["equiv"].as_object_mut().unwrap().remove("pins");
            }
            if part_obj["p"]["equiv"]["units"].is_null() {
                part_obj["p"]["equiv"].as_object_mut().unwrap().remove("units");
            }
            parts.push(part_obj);
            let doc = json!({ "bsc": 1, "name": "t", "parts": parts, "wires": [], "labels": [] });
            n += 1;
            let r = bs_engine::load(&doc.to_string()).map_err(|d| format!("{:?}", d.first().map(|d| d.message.clone()))).and_then(|c| bs_engine::analysis::op(&c).map(|_| ()).map_err(|d| format!("{:?}", d.first().map(|d| d.message.clone()))));
            if let Err(m) = r {
                bad.push(format!("{} ({}): {m}", o.mpn, o.family));
            }
        }
        eprintln!("{n} multi-pin records, {} failed", bad.len());
        for b in bad.iter().take(30) {
            eprintln!("  {b}");
        }
        assert!(bad.is_empty(), "{} of {n} records do not load", bad.len());
    }

    /// End to end through ngspice: a power MOSFET subcircuit with Kelvin and thermal pins, a NAND gate and an amplifier.
    #[test]
    fn worker_fits_a_mosfet_a_gate_and_an_amplifier_through_ngspice() {
        bs_ngspice::require_ngspice!();
        let dir = std::env::temp_dir().join(format!("bs-equiv-multi-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("m.lib");
        std::fs::write(
            &file,
            "* multi-pin test models
.SUBCKT MYFET drain gate source source_k Tj Tcase
M1 d1 g1 source source NM W=1 L=1
.MODEL NM NMOS(LEVEL=1 VTO=3 KP=20 LAMBDA=0.02)
Rd drain d1 5m
Rg gate g1 2
Cgs g1 source 2n
Cgd g1 d1 100p
Dbody source drain DB
.MODEL DB D(IS=1e-12 N=1 RS=4m)
Rk source_k source 1m
Rt Tj Tcase 1
.ENDS MYFET
.SUBCKT SN74AC00 Y A B VCC GND
BY Y GND V = {V(VCC,GND)} * ((V(A,GND) > V(VCC,GND)/2 && V(B,GND) > V(VCC,GND)/2) ? 0 : 1)
DSTOP 0 0 NETSTOP
.ENDS SN74AC00
.SUBCKT MYAMP INP INN OUT VCC GND
Rin INP GND 10Meg
Rin2 INN GND 10Meg
Iq VCC GND 2m
E1 OUT GND VALUE = {1000*(V(INP,GND)-V(INN,GND))}
.ENDS MYAMP
.MODEL NETSTOP D(RON=1 ROFF=1K EPSILON=0.5)
",
        )
        .unwrap();
        let mut w = crate::equiv::EquivWorker::new(vec![]);
        let job = |name: &str, line: usize| EquivJob { id: name.into(), mpn: name.into(), kind: "other".into(), path: file.clone(), line, native_only: false, mode: "multi".into() };
        let o = w.run(&job("MYFET", 2));
        assert_eq!(o.status, "fit", "{}", o.reason);
        assert_eq!(o.family, "mos", "{}", o.how);
        let e = o.equiv.as_ref().unwrap();
        assert_eq!((e["units"][1]["type"].as_str(), &e["units"][1]["pins"]), (Some("res"), &json!([3, 2])), "the Kelvin source: {e}");
        let e = &e["units"][0];
        assert_eq!((e["type"].as_str(), e["variant"].as_str()), (Some("nmos"), Some("power")));
        assert_eq!(e["pins"], json!([0, 1, 2]));
        let p = &e["p"];
        assert!((p["vto"].as_f64().unwrap() - 3.0).abs() < 0.25, "{p}");
        assert!((p["kp"].as_f64().unwrap() / 20.0 - 1.0).abs() < 0.2, "{p}");
        assert!((p["rd"].as_f64().unwrap() / 0.005 - 1.0).abs() < 0.4, "{p}");
        assert!(p["cgd"].as_f64().unwrap() > 50e-12 && p["cgd"].as_f64().unwrap() < 200e-12, "{p}");
        assert!(p["cgs"].as_f64().unwrap() > 1e-9 && p["cgs"].as_f64().unwrap() < 3e-9, "{p}");
        assert!(o.err < 0.1, "rms {}", o.err);
        let o = w.run(&job("SN74AC00", 14));
        assert_eq!(o.status, "fit", "{}", o.reason);
        // a gate with supply pins runs as the powered block (DSTOP keeps the one-element vendor network out)
        assert_eq!(o.family, "gate", "{}", o.how);
        let e = o.equiv.as_ref().unwrap();
        assert_eq!((e["variant"].as_str(), &e["pins"]), (Some("nand2_p"), &json!([1, 2, 0, 3, 4])));
        let o = w.run(&job("MYAMP", 18));
        assert_eq!(o.status, "fit", "{}", o.reason);
        // an amplifier is no template's part: the vendor network runs it when its elements translate, else the
        // generic N-port loads the pins
        assert!(matches!(o.family.as_str(), "network" | "nport"), "{} {}", o.family, o.how);
        if o.family == "nport" {
            let p = &o.equiv.as_ref().unwrap()["p"];
            // 2 mA at 5 V on VCC (pin 3) to GND (pin 4): 0.4 mS; the 10 Mohm inputs: 100 nS to GND
            assert!((p["g3_4"].as_f64().unwrap() / 4e-4 - 1.0).abs() < 0.05, "{p}");
            assert!((p["g0_4"].as_f64().unwrap() / 1e-7 - 1.0).abs() < 0.2, "{p}");
            assert!(p.get("g2_4").is_none(), "the output is left open: {p}");
        } else {
            assert_eq!(o.equiv.as_ref().unwrap()["type"], "multi", "{}", o.how);
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    // ------------------------------------------------------------------------------------ wide gates, flip-flops, counters

    #[test]
    fn wide_gate_pins_logic_families_and_sizes() {
        let w = wide_pins(&names("Y A B C VCC AGND")).unwrap();
        assert_eq!((w.inputs.clone(), w.out, w.vcc, w.gnd), (vec![1, 2, 3], 0, Some(4), Some(5)));
        let w = wide_pins(&names("IN1 IN2 IN3 IN4 OUT")).unwrap();
        assert_eq!((w.inputs.len(), w.out, w.vcc), (4, 4, None));
        assert_eq!(wide_pins(&names("1A 1B 1C 1D 1Y")).unwrap().inputs, vec![0, 1, 2, 3]);
        assert_eq!(wide_pins(&names("A B C D E F Y VDD VGND")).unwrap().inputs.len(), 6);
        // pins that are not inputs, the output or a supply keep it out; so do two outputs and fewer than three inputs
        assert!(wide_pins(&names("A B C Y EN VCC GND")).is_none());
        assert!(wide_pins(&names("A B Y VCC GND")).is_none());
        assert!(wide_pins(&names("A B C D Y Z")).is_none());
        assert!(wide_pins(&names("A B C")).is_none());
        // truth functions and the rows that are measured
        assert!(wide_fn("nand", 0b011, 3) && !wide_fn("nand", 0b111, 3) && wide_fn("nor", 0, 4) && !wide_fn("or", 0, 4) && wide_fn("and", 0b1111, 4));
        assert_eq!(wide_rows(4).len(), 16);
        assert!(wide_rows(8).len() < 40 && wide_rows(8).contains(&0) && wide_rows(8).contains(&255) && wide_rows(8).contains(&(255 ^ 4)));
        assert_eq!((wide_size(3), wide_size(4), wide_size(5), wide_size(8)), (3, 4, 8, 8));
        // the family and the supply the part is checked at come from the part name
        assert_eq!(logic_family("SN74HCT20"), ("hct", 5.0));
        assert_eq!(logic_family("74LS10"), ("ls", 5.0));
        assert_eq!(logic_family("54L20"), ("ls", 5.0));
        assert_eq!(logic_family("SN74LV10A"), ("lvc", 3.3));
        assert_eq!(logic_family("74AC11"), ("ahc", 5.0));
        assert_eq!(logic_family("CD4023A"), ("cd4000", 5.0));
        assert_eq!(logic_family("MYGATE"), ("hc", 5.0));
    }

    #[test]
    fn wide_gate_records_name_the_engine_gate_and_its_pins() {
        let job = EquivJob { id: "x".into(), mpn: "SN74HC10".into(), kind: "logic".into(), path: Default::default(), line: 0, native_only: false, mode: "multi".into() };
        // three inputs with supply pins: nand3_p, pins in1 in2 in3 out VCC GND
        let w = wide_pins(&names("Y A B C VCC AGND")).unwrap();
        let o = wide_record(&job, &w, "nand", 5.0, "hc", Some(9e-9), false);
        let e = o.equiv.unwrap();
        assert_eq!((e["type"].as_str(), e["variant"].as_str()), (Some("gate"), Some("nand3_p")));
        assert_eq!(e["pins"], json!([1, 2, 3, 0, 4, 5]));
        assert_eq!((e["p"]["family"].as_str(), e["p"]["tpd"].as_f64()), (Some("hc"), Some(9e-9)));
        assert!(e["p"].get("vcc").is_none());
        // five inputs and no supply pins: and8 with copies of input 1, internal supply
        let w = wide_pins(&names("A B C D E Y")).unwrap();
        let e = wide_record(&job, &w, "and", 3.3, "lvc", None, false).equiv.unwrap();
        assert_eq!(e["variant"], "and8");
        assert_eq!(e["pins"], json!([0, 1, 2, 3, 4, 0, 0, 0, 5]));
        assert_eq!(e["p"]["vcc"], 3.3);
        assert!(e["p"].get("tpd").is_none());
    }

    #[test]
    fn flip_flop_and_counter_pins_and_controls() {
        let f = ff_pins(&names("CLRBAR D CLK PREBAR Q QBAR")).unwrap();
        assert_eq!((f.d, f.clk, f.q, f.qn), (1, 2, 4, 5));
        // active-low controls idle high
        assert_eq!(f.ctl, vec![(0, true), (3, true)]);
        let f = ff_pins(&names("C D Q QN R S VCC GND")).unwrap();
        assert_eq!(f.ctl, vec![(4, false), (5, false)], "a plain R / S is guessed active high");
        assert!(ff_pins(&names("CLK D Q")).is_none(), "no Q-bar output: the live block needs both");
        assert!(ff_pins(&names("CLK J K Q QBAR")).is_none(), "a JK flip-flop is not a D flip-flop");
        assert!(ff_pins(&names("1CLK 1D 1Q 1QBAR 2CLK 2D 2Q 2QBAR")).is_none(), "two units in one subcircuit");
        assert_eq!(ctl_kind("CLRBAR"), Some((Ctl::Reset, true)));
        assert_eq!(ctl_kind("LOADBAR"), Some((Ctl::Load, true)));
        assert_eq!(ctl_kind("ENP"), Some((Ctl::Enable, true)));
        assert_eq!(ctl_kind("ENTBAR"), Some((Ctl::Enable, false)));
        assert_eq!(ctl_kind("MR"), Some((Ctl::Reset, false)));
        assert_eq!(ctl_kind("RN"), Some((Ctl::Reset, true)));
        assert_eq!(ctl_kind("1PREBAR"), Some((Ctl::Reset, true)));
        assert_eq!(ctl_kind("U/DBAR"), None);
        let c = cnt_pins(&names("CLK ENP ENT CLRBAR LOADBAR A B C D QA QB QC QD RCO")).unwrap();
        assert_eq!((c.clk, c.q), (0, [9, 10, 11, 12]));
        assert_eq!((c.ctl.len(), c.data.len(), c.carry), (4, 4, vec![13]));
        assert!(cnt_pins(&names("CPU CPD MR D0 D1 D2 D3 PLBAR Q0 Q1 Q2 Q3")).is_none(), "up/down counters are not mapped");
        assert!(cnt_pins(&names("CLK Q0 Q1 Q2")).is_none());
        let c = cnt_pins(&names("CLK Q0 Q1 Q2 Q3 VCC GND")).unwrap();
        assert!(c.ctl.is_empty());
        // the idle-level combinations: the guess first, then one change, then two ...
        let cb = level_combos(&[true, false, true], 10);
        assert_eq!(cb[0], vec![true, false, true]);
        assert_eq!(cb.len(), 8);
        assert!(cb[1..4].iter().all(|c| c.iter().zip([true, false, true]).filter(|(a, b)| *a != b).count() == 1));
    }

    /// Build a circuit with `equiv` (a record's equiv object) on a subcircuit box with the pins `pinout`; every pin k sits at
    /// [8k, 0] and `drive[k]` is the part placed on it: a `vdc` / `vpulse` source, a 1 kOhm load to ground, or nothing.
    fn engine_doc(e: &Value, pinout: &str, drive: &[(&str, Value)]) -> bs_engine::Circuit {
        let n = pinout.split_whitespace().count();
        let mut parts = vec![json!({ "id": "G", "type": "gnd", "pins": [[0, 4]] })];
        for (k, (ty, p)) in drive.iter().enumerate() {
            let x = 8 * k as i32;
            match *ty {
                "load" => parts.push(json!({ "id": format!("RL{k}"), "type": "res", "pins": [[x, 0], [0, 4]], "p": { "r": 1000 } })),
                "" => {}
                _ => parts.push(json!({ "id": format!("V{k}"), "type": ty, "pins": [[x, 0], [0, 4]], "p": p })),
            }
        }
        let pins: Vec<Value> = (0..n).map(|k| json!([8 * k as i32, 0])).collect();
        parts.push(json!({ "id": "U1", "type": "subckt", "pins": pins, "p": { "model": "X", "modelId": "x", "pinout": pinout,
            "equiv": { "type": e["type"], "variant": e["variant"], "p": e["p"], "pins": e["pins"], "approx": true, "how": "test" } } }));
        let doc = json!({ "bsc": 1, "name": "t", "parts": parts, "wires": [], "labels": [] });
        let c = bs_engine::load(&doc.to_string()).unwrap_or_else(|d| panic!("{:?}", d.iter().map(|d| d.message.clone()).collect::<Vec<_>>()));
        assert!(!c.diags.iter().any(|d| d.severity == bs_engine::Severity::Error), "{:#?}", c.diags);
        c
    }

    /// Current (A) into the load on pin k at time t of a transient.
    fn load_i(w: &bs_engine::Waves, k: usize, t: f64) -> f64 {
        let s = w.get(&format!("I(RL{k})")).unwrap_or_else(|| panic!("no I(RL{k}) in {:?}", w.series.iter().map(|s| s.name.clone()).collect::<Vec<_>>()));
        let j = w.t.partition_point(|&x| x < t).min(w.t.len() - 1);
        s.values[j].abs()
    }

    #[test]
    fn a_wide_gate_record_computes_the_function_in_the_engine() {
        let job = EquivJob { id: "x".into(), mpn: "SN74HC10".into(), kind: "logic".into(), path: Default::default(), line: 0, native_only: false, mode: "multi".into() };
        let pinout = "Y:r A:l B:l C:l VCC:t AGND:b";
        let w = wide_pins(&names("Y A B C VCC AGND")).unwrap();
        let e = wide_record(&job, &w, "nand", 5.0, "hc", None, false).equiv.unwrap();
        for (abc, high) in [([5.0, 5.0, 5.0], false), ([5.0, 5.0, 0.0], true), ([0.0, 5.0, 5.0], true), ([0.0, 0.0, 0.0], true)] {
            let dc = |v: f64| json!({ "v": v });
            let drive = [("load", json!({})), ("vdc", dc(abc[0])), ("vdc", dc(abc[1])), ("vdc", dc(abc[2])), ("vdc", dc(5.0)), ("", json!({}))];
            let c = engine_doc(&e, pinout, &drive);
            let w = bs_engine::analysis::tran(&c, 200e-9, 1e-9).unwrap();
            let i = load_i(&w, 0, 190e-9);
            assert_eq!(i > 2e-3, high, "{abc:?}: output current {i} A");
        }
        // five inputs: the three extra inputs of and8 repeat input 1
        let w5 = wide_pins(&names("A B C D E Y")).unwrap();
        let e = wide_record(&job, &w5, "and", 5.0, "hc", None, false).equiv.unwrap();
        for (bits, high) in [(0b11111u32, true), (0b11110, false), (0b01111, false)] {
            let drive: Vec<(&str, Value)> = (0..5).map(|i| ("vdc", json!({ "v": if bits >> i & 1 == 1 { 5.0 } else { 0.0 } }))).chain([("load", json!({}))]).collect();
            let c = engine_doc(&e, "A:l B:l C:l D:l E:l Y:r", &drive);
            let w = bs_engine::analysis::tran(&c, 200e-9, 1e-9).unwrap();
            assert_eq!(load_i(&w, 5, 190e-9) > 2e-3, high, "{bits:05b}");
        }
    }

    #[test]
    fn a_dff_record_captures_d_on_the_rising_edge_in_the_engine() {
        let job = EquivJob { id: "x".into(), mpn: "SN74HC74".into(), kind: "logic".into(), path: Default::default(), line: 0, native_only: false, mode: "multi".into() };
        let f = ff_pins(&names("CLRBAR D CLK PREBAR Q QBAR")).unwrap();
        let c = FfCheck { tpd: Some(12e-9), held: vec![(0, true), (3, true)] };
        let o = dff_record(&job, &f, &c, &names("CLRBAR D CLK PREBAR Q QBAR"), 5.0);
        assert!(o.how.contains("rising edge") && o.detail.contains("CLRBAR high") && how_problems(&o.how).is_empty(), "{} | {} | {:?}", o.how, o.detail, how_problems(&o.how));
        let e = o.equiv.unwrap();
        assert_eq!(e["pins"], json!([1, 2, 4, 5]));
        let clk = json!({ "v1": 0, "v2": 5, "delay": 1e-7, "rise": 1e-8, "fall": 1e-8, "width": 5e-7, "period": 1e-6 });
        // D high from 1.5 us to 3.5 us; the edges are at 0.1, 1.1, 2.1, 3.1, 4.1 us
        let d = json!({ "v1": 0, "v2": 5, "delay": 1.5e-6, "rise": 1e-8, "fall": 1e-8, "width": 2e-6, "period": 1e-5 });
        let drive = [("vdc", json!({ "v": 5 })), ("vpulse", d), ("vpulse", clk), ("vdc", json!({ "v": 5 })), ("load", json!({})), ("load", json!({}))];
        let c = engine_doc(&e, "CLRBAR:l D:l CLK:l PREBAR:l Q:r QBAR:r", &drive);
        let w = bs_engine::analysis::tran(&c, 5e-6, 2e-8).unwrap();
        for (t, q) in [(0.9e-6, false), (1.9e-6, false), (2.4e-6, true), (3.4e-6, true), (4.0e-6, true), (4.6e-6, false)] {
            assert_eq!(load_i(&w, 4, t) > 2e-3, q, "Q at {t}");
            assert_eq!(load_i(&w, 5, t) > 2e-3, !q, "QN at {t}");
        }
    }

    #[test]
    fn a_counter_record_counts_in_binary_in_the_engine() {
        let job = EquivJob { id: "x".into(), mpn: "SN74HC161".into(), kind: "logic".into(), path: Default::default(), line: 0, native_only: false, mode: "multi".into() };
        let nm = names("CLK CLRBAR QA QB QC QD RCO");
        let c = cnt_pins(&nm).unwrap();
        let o = counter_record(&job, &c, &CntCheck { tpd: Some(15e-9), held: vec![true] }, &nm, 5.0);
        assert!(o.how.contains("counts 0 to 15") && o.detail.contains("CLRBAR high") && o.detail.contains("RCO") && how_problems(&o.how).is_empty(), "{} | {} | {:?}", o.how, o.detail, how_problems(&o.how));
        let e = o.equiv.unwrap();
        assert_eq!(e["pins"], json!([0, 2, 3, 4, 5]));
        let clk = json!({ "v1": 0, "v2": 5, "delay": 1e-7, "rise": 1e-8, "fall": 1e-8, "width": 5e-7, "period": 1e-6 });
        let drive = [("vpulse", clk), ("vdc", json!({ "v": 5 })), ("load", json!({})), ("load", json!({})), ("load", json!({})), ("load", json!({})), ("", json!({}))];
        let cir = engine_doc(&e, "CLK:l CLRBAR:l QA:r QB:r QC:r QD:r RCO:r", &drive);
        let w = bs_engine::analysis::tran(&cir, 20.5e-6, 2e-8).unwrap();
        // after n rising edges (the n-th at 0.1 + (n - 1) us) the count is n mod 16
        for n in [1usize, 5, 9, 16, 17] {
            let t = 0.1e-6 + (n - 1) as f64 * 1e-6 + 0.4e-6;
            let count: usize = (0..4).map(|b| ((load_i(&w, 2 + b, t) > 2e-3) as usize) << b).sum();
            assert_eq!(count, n % 16, "after {n} edges");
        }
    }

    /// By hand: `BSPICE_EQUIV_ONE=<library file>|<line of .SUBCKT>|<name>|<catalog kind> BSPICE_EQUIV_DEBUG=1 cargo test -p bs-models
    /// --lib equiv_one -- --ignored --nocapture` runs one vendor subcircuit through the multi-pin benches and prints the answer.
    #[test]
    #[ignore]
    fn equiv_one_subcircuit_by_hand() {
        let Ok(spec) = std::env::var("BSPICE_EQUIV_ONE") else { return };
        let f: Vec<&str> = spec.split('|').collect();
        let mut w = crate::equiv::EquivWorker::new(vec![]);
        let job = EquivJob { id: f[2].into(), mpn: f[2].into(), kind: f.get(3).unwrap_or(&"other").to_string(), path: f[0].into(), line: f[1].parse().unwrap(), native_only: false, mode: "multi".into() };
        let o = w.run(&job);
        eprintln!("{} {} {}
{}
{:?}", o.status, o.family, o.reason, o.how, o.equiv);
    }

    #[test]
    fn an_output_against_both_pulls_is_driven_or_released() {
        assert_eq!(out3(4.9, 5.0, 5.0), Out3::High);
        assert_eq!(out3(0.0, 0.1, 5.0), Out3::Low);
        // follows the pull: released (also when a weak internal pull-down drags the pull-up a little)
        assert_eq!(out3(0.0, 5.0, 5.0), Out3::Hiz);
        assert_eq!(out3(0.05, 4.2, 5.0), Out3::Hiz);
        // a weak keeper that holds the middle against both pulls is neither
        assert_eq!(out3(2.5, 2.6, 5.0), Out3::Other);
    }

    #[test]
    fn tri_state_pins_and_records() {
        let t = tri_pins(&names("Y A OEZ VCC AGND")).unwrap();
        assert_eq!((t.a, t.oe, t.out, t.vcc, t.gnd), (1, 2, 0, Some(3), Some(4)));
        assert!(tri_pins(&names("Y A B OE")).is_none() && tri_pins(&names("Y A OEZ EXTRA")).is_none() && tri_pins(&names("Y OEZ")).is_none());
        let job = EquivJob { id: "x".into(), mpn: "SN74ALVCH162244".into(), kind: "other".into(), path: Default::default(), line: 0, native_only: false, mode: "multi".into() };
        assert_eq!(logic_family("SN74ALVCH162244"), ("lvc", 3.3));
        assert_eq!(logic_family("SN74AUC1G04"), ("lvc", 1.8));
        assert_eq!(logic_family("SN74AHCT1624"), ("hct", 5.0));
        let e = tri_record(&job, &t, false, false, 3.3, "lvc").equiv.unwrap();
        assert_eq!((e["variant"].as_str(), &e["pins"]), (Some("tri_buf_p"), &json!([1, 2, 0, 3, 4])));
        let t2 = tri_pins(&names("A OE Y")).unwrap();
        let e = tri_record(&job, &t2, true, false, 5.0, "hc").equiv.unwrap();
        assert_eq!((e["variant"].as_str(), &e["pins"], e["p"]["vcc"].as_f64()), (Some("tri_inv"), &json!([0, 1, 2]), Some(5.0)));
    }

    #[test]
    fn a_tri_state_record_drives_with_the_enable_low_and_releases_with_it_high() {
        let job = EquivJob { id: "x".into(), mpn: "SN74HC125".into(), kind: "other".into(), path: Default::default(), line: 0, native_only: false, mode: "multi".into() };
        let nm = names("Y A OEZ VCC AGND");
        let t = tri_pins(&nm).unwrap();
        let e = tri_record(&job, &t, false, false, 5.0, "hc").equiv.unwrap();
        for (a, oe, driven_high, released) in [(5.0, 0.0, true, false), (0.0, 0.0, false, false), (5.0, 5.0, false, true)] {
            let dc = |v: f64| json!({ "v": v });
            let drive = [("load", json!({})), ("vdc", dc(a)), ("vdc", dc(oe)), ("vdc", dc(5.0)), ("", json!({}))];
            let c = engine_doc(&e, "Y:r A:l OEZ:l VCC:t AGND:b", &drive);
            let w = bs_engine::analysis::tran(&c, 200e-9, 1e-9).unwrap();
            let i = load_i(&w, 0, 190e-9);
            assert_eq!(i > 2e-3, driven_high, "A {a} OE {oe}: {i}");
            assert_eq!(i < 1e-5, released || !driven_high, "A {a} OE {oe}: {i}");
        }
    }

    // a vendor-style library for the bench: a 3-input NAND with supply pins, a 4-input AND with implicit supply, an AND-OR-INVERT
    // that is not a plain gate, a master-slave D flip-flop (plain, and with a clear), an up counter of four of them, a down counter, an open-collector NAND3
    // DSTOP is a shorted ideal diode with Epsilon: the vendor network refuses such a model, so these
    // parts test the engine blocks
    const SEQ_LIB: &str = "* sequential and wide-gate test models
.SUBCKT NAND3X Y A B C VCC GND
BY Y GND V = {V(VCC,GND)} * (((V(A,GND) > V(VCC,GND)/2) && (V(B,GND) > V(VCC,GND)/2) && (V(C,GND) > V(VCC,GND)/2)) ? 0 : 1)
DSTOP 0 0 NETSTOP
.ENDS NAND3X
.SUBCKT AND4X IN1 IN2 IN3 IN4 OUT
BO OUT 0 V = ((V(IN1) > 2.5) && (V(IN2) > 2.5) && (V(IN3) > 2.5) && (V(IN4) > 2.5)) ? 5 : 0
DSTOP 0 0 NETSTOP
.ENDS AND4X
.SUBCKT AOI22X A B C D Y
BO Y 0 V = (((V(A) > 2.5) && (V(B) > 2.5)) || ((V(C) > 2.5) && (V(D) > 2.5))) ? 0 : 5
.ENDS AOI22X
.MODEL SWM SW(VT=2.5 VH=0.1 RON=100 ROFF=1e12)
.MODEL SWH SW(VT=3.0 VH=0.1 RON=100 ROFF=1e12)
.SUBCKT MYDFF D CLK Q QN
BCN CLKN 0 V = V(CLK) < 2.0 ? 5 : 0
S1 D M CLKN 0 SWM
CM M 0 1p
S2 M S CLK 0 SWH
CS S 0 1p
BQ Q 0 V = V(S) > 2.5 ? 5 : 0
BQN QN 0 V = V(S) > 2.5 ? 0 : 5
DSTOP 0 0 NETSTOP
.ENDS MYDFF
.SUBCKT FFCLR CLRBAR D CLK Q QBAR
X1 DD CLK Q QBAR MYDFF
BD DD 0 V = V(CLRBAR) > 2.5 ? V(D) : 0
.ENDS FFCLR
.SUBCKT UPCNT CLK QA QB QC QD
X0 QAN CLK QA QAN MYDFF
X1 QBN QAN QB QBN MYDFF
X2 QCN QBN QC QCN MYDFF
X3 QDN QCN QD QDN MYDFF
.ENDS UPCNT
.SUBCKT OCNAND3 A B C Y
BY Y 0 I = ((V(A) > 2.5) && (V(B) > 2.5) && (V(C) > 2.5)) ? V(Y)/10 : 0
DSTOP 0 0 NETSTOP
.ENDS OCNAND3
.SUBCKT TRIBUF Y A OEZ VCC AGND
BN N1 0 V = V(A) > 2.5 ? 5 : 0
BE EN 0 V = V(OEZ) < 2.5 ? 5 : 0
S1 N1 Y EN 0 SWM
DSTOP 0 0 NETSTOP
.ENDS TRIBUF
.SUBCKT TRIINV Y A OE
BN N1 0 V = V(A) > 2.5 ? 0 : 5
BE EN 0 V = V(OE) < 2.5 ? 5 : 0
S1 N1 Y EN 0 SWM
DSTOP 0 0 NETSTOP
.ENDS TRIINV
.SUBCKT TRIHIGH Y A OE
BN N1 0 V = V(A) > 2.5 ? 5 : 0
BE EN 0 V = V(OE) > 2.5 ? 5 : 0
S1 N1 Y EN 0 SWM
.ENDS TRIHIGH
.SUBCKT DOWNCNT CLK QA QB QC QD
X0 QAN CLK QA QAN MYDFF
X1 QBN QA QB QBN MYDFF
X2 QCN QB QC QCN MYDFF
X3 QDN QC QD QDN MYDFF
.ENDS DOWNCNT
.MODEL NETSTOP D(RON=1 ROFF=1K EPSILON=0.5)
";

    #[test]
    fn worker_maps_wide_gates_flip_flops_and_counters_through_ngspice() {
        bs_ngspice::require_ngspice!();
        let dir = std::env::temp_dir().join(format!("bs-equiv-seq-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("s.lib");
        std::fs::write(&file, SEQ_LIB).unwrap();
        let line_of = |name: &str| SEQ_LIB.lines().position(|l| l.to_ascii_uppercase().starts_with(&format!(".SUBCKT {name} "))).unwrap() + 1;
        let mut w = crate::equiv::EquivWorker::new(vec![]);
        let job = |name: &str| EquivJob { id: name.into(), mpn: name.into(), kind: "other".into(), path: file.clone(), line: line_of(name), native_only: false, mode: "multi".into() };
        // 3-input NAND with supply pins: gate nand3_p
        let o = w.run(&job("NAND3X"));
        assert_eq!((o.status.as_str(), o.family.as_str()), ("fit", "gate"), "{} {}", o.reason, o.how);
        let e = o.equiv.as_ref().unwrap();
        assert_eq!((e["variant"].as_str(), &e["pins"]), (Some("nand3_p"), &json!([1, 2, 3, 0, 4, 5])), "{e}");
        // 4-input AND, implicit supply: and4 with the internal supply value
        let o = w.run(&job("AND4X"));
        assert_eq!((o.status.as_str(), o.family.as_str()), ("fit", "gate"), "{} {}", o.reason, o.how);
        let e = o.equiv.as_ref().unwrap();
        assert_eq!((e["variant"].as_str(), &e["pins"], e["p"]["vcc"].as_f64()), (Some("and4"), &json!([0, 1, 2, 3, 4]), Some(5.0)), "{e}");
        // open-collector 3-input NAND (the table only shows with a pull-up): gate with od
        let o = w.run(&job("OCNAND3"));
        assert_eq!((o.status.as_str(), o.family.as_str()), ("fit", "gate"), "{} {}", o.reason, o.how);
        let e = o.equiv.as_ref().unwrap();
        assert_eq!((e["variant"].as_str(), e["p"]["od"].as_i64()), (Some("nand3"), Some(1)), "{e}");
        assert!(o.how.contains("open-collector"), "{}", o.how);
        // AND-OR-INVERT: not a plain gate; the vendor's own network runs it, else the N-port
        let o = w.run(&job("AOI22X"));
        assert!(matches!(o.family.as_str(), "network" | "nport"), "{} {}", o.family, o.how);
        if o.family == "nport" {
            // the family's last reason is diagnostic text and stays in `detail`; the short `how` says what loads the pins
            assert!(o.detail.contains("wide-mismatch"), "{}", o.detail);
            assert!(o.how.starts_with("Measured on the vendor model at 5 V. Supply current "), "{}", o.how);
            assert!(o.how.ends_with("Not modelled: the part's function."), "{}", o.how);
            assert!(how_problems(&o.how).is_empty(), "{:?}", how_problems(&o.how));
        }
        // tri-state buffers: active-low enable maps (with supply pins -> _p); an inverter; an active-high enable does not
        let o = w.run(&job("TRIBUF"));
        assert_eq!((o.status.as_str(), o.family.as_str()), ("fit", "gate"), "{} {}", o.reason, o.how);
        let e = o.equiv.as_ref().unwrap();
        assert_eq!((e["variant"].as_str(), &e["pins"]), (Some("tri_buf_p"), &json!([1, 2, 0, 3, 4])), "{e}");
        let o = w.run(&job("TRIINV"));
        let e = o.equiv.as_ref().unwrap();
        assert_eq!((o.family.as_str(), e["variant"].as_str(), &e["pins"], e["p"]["vcc"].as_f64()), ("gate", Some("tri_inv"), &json!([1, 2, 0]), Some(5.0)), "{} {}", o.reason, o.how);
        // enabled by a high level: the same block behind an inverter on the enable
        let o = w.run(&job("TRIHIGH"));
        let e = o.equiv.as_ref().unwrap();
        assert_eq!((o.status.as_str(), o.family.as_str(), &e["type"], &e["nodes"]), ("fit", "gate", &json!("multi"), &json!(1)), "{} {}", o.reason, o.how);
        assert_eq!((&e["units"][0]["pins"], &e["units"][1]["pins"]), (&json!([2, 3]), &json!([1, 3, 0])));
        assert!(o.how.contains("while the enable is high"), "{}", o.how);
        assert!(how_problems(&o.how).is_empty(), "{:?}", how_problems(&o.how));
        // the live box: Y against 10 kOhm to a 2 V rail follows A while OE is high and rests on the rail while it is low
        let y = |a: f64, oe: f64| -> f64 {
            let v = |id: &str, x: i64, v: f64| json!({ "id": id, "type": "vdc", "pins": [[x, 0], [x, 4]], "p": { "v": v } });
            let doc = json!({ "bsc": 1, "name": "t", "parts": [
                { "id": "U1", "type": "subckt", "pins": [[0, 0], [10, 0], [20, 0]], "p": { "model": "X", "modelId": "x", "pinout": "Y:r A:l OE:l", "equiv": e } },
                v("VA", 10, a), v("VE", 20, oe), v("VR", 30, 2.0),
                { "id": "R1", "type": "res", "pins": [[0, 0], [30, 0]], "p": { "r": 10000 } },
                { "id": "G1", "type": "gnd", "pins": [[10, 4]] }, { "id": "G2", "type": "gnd", "pins": [[20, 4]] }, { "id": "G3", "type": "gnd", "pins": [[30, 4]] }],
                "wires": [], "labels": [] });
            let op = bs_engine::analysis::op(&bs_engine::load(&doc.to_string()).unwrap()).unwrap();
            let k = op.part_ids.iter().position(|i| i == "R1").unwrap();
            2.0 + op.pin_i[k][0] * 10000.0
        };
        assert!(y(5.0, 5.0) > 4.0 && y(0.0, 5.0) < 0.5, "driven: {} and {}", y(5.0, 5.0), y(0.0, 5.0));
        assert!((y(5.0, 0.0) - 2.0).abs() < 0.05 && (y(0.0, 0.0) - 2.0).abs() < 0.05, "released: {} and {}", y(5.0, 0.0), y(0.0, 0.0));
        // D flip-flop, plain and with a clear (held inactive)
        let o = w.run(&job("MYDFF"));
        assert_eq!((o.status.as_str(), o.family.as_str()), ("fit", "dff"), "{} {}", o.reason, o.how);
        assert_eq!(o.equiv.as_ref().unwrap()["pins"], json!([0, 1, 2, 3]));
        let o = w.run(&job("FFCLR"));
        assert_eq!((o.status.as_str(), o.family.as_str()), ("fit", "dff"), "{} {}", o.reason, o.how);
        let e = o.equiv.as_ref().unwrap();
        assert_eq!(e["pins"], json!([1, 2, 3, 4]));
        assert!(o.detail.contains("CLRBAR high") && o.how.contains("rising edge"), "{} | {}", o.how, o.detail);
        assert!(e["p"]["tpd"].as_f64().is_some_and(|t| t > 0.0 && t < 50e-9), "{e}");
        // binary up counter: counter4; a down counter is refused
        let o = w.run(&job("UPCNT"));
        assert_eq!((o.status.as_str(), o.family.as_str()), ("fit", "counter4"), "{} {}", o.reason, o.how);
        assert_eq!(o.equiv.as_ref().unwrap()["pins"], json!([0, 1, 2, 3, 4]));
        let o = w.run(&job("DOWNCNT"));
        assert!(matches!(o.family.as_str(), "network" | "nport"), "{} {}", o.family, o.how);
        if o.family == "nport" {
            assert!(o.detail.contains("counter-mismatch") || o.detail.contains("network:"), "{}", o.detail);
            assert!(o.how.ends_with("Not modelled: the part's function."), "{}", o.how);
            assert!(how_problems(&o.how).is_empty(), "{:?}", how_problems(&o.how));
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    const REG_LIB: &str = "
.MODEL SWM SW(VT=2.5 VH=0.1 RON=100 ROFF=1e12)
.MODEL SWH SW(VT=3.0 VH=0.1 RON=100 ROFF=1e12)
.SUBCKT MYDFF D CLK Q QN
BCN CLKN 0 V = V(CLK) < 2.0 ? 5 : 0
S1 D M CLKN 0 SWM
CM M 0 1p
S2 M S CLK 0 SWH
CS S 0 1p
BQ Q 0 V = V(S) > 2.5 ? 5 : 0
BQN QN 0 V = V(S) > 2.5 ? 0 : 5
.ENDS MYDFF
* decade counter with a synchronous clear (CLR high)
.SUBCKT DECCNT CLR CLK QA QB QC QD RCO
BD0 D0 0 V = V(CLR) > 2.5 ? 0 : (V(QA) > 2.5 ? 0 : 5)
BD1 D1 0 V = V(CLR) > 2.5 ? 0 : (((V(QB) > 2.5) != ((V(QA) > 2.5) && !(V(QD) > 2.5))) ? 5 : 0)
BD2 D2 0 V = V(CLR) > 2.5 ? 0 : (((V(QC) > 2.5) != ((V(QA) > 2.5) && (V(QB) > 2.5))) ? 5 : 0)
BD3 D3 0 V = V(CLR) > 2.5 ? 0 : ((((V(QA) > 2.5) && (V(QB) > 2.5) && (V(QC) > 2.5)) || ((V(QD) > 2.5) && !(V(QA) > 2.5))) ? 5 : 0)
X0 D0 CLK QA N0 MYDFF
X1 D1 CLK QB N1 MYDFF
X2 D2 CLK QC N2 MYDFF
X3 D3 CLK QD N3 MYDFF
BRCO RCO 0 V = ((V(QA) > 2.5) && (V(QD) > 2.5)) ? 5 : 0
.ENDS DECCNT
* 3-bit binary counter on the falling edge of CPBAR, synchronous clear (MR high)
.SUBCKT FALLCNT CPBAR MR QA QB QC
BCI CI 0 V = V(CPBAR) > 2.5 ? 0 : 5
BD0 D0 0 V = V(MR) > 2.5 ? 0 : (V(QA) > 2.5 ? 0 : 5)
BD1 D1 0 V = V(MR) > 2.5 ? 0 : (((V(QB) > 2.5) != (V(QA) > 2.5)) ? 5 : 0)
BD2 D2 0 V = V(MR) > 2.5 ? 0 : (((V(QC) > 2.5) != ((V(QA) > 2.5) && (V(QB) > 2.5))) ? 5 : 0)
X0 D0 CI QA N0 MYDFF
X1 D1 CI QB N1 MYDFF
X2 D2 CI QC N2 MYDFF
.ENDS FALLCNT
* 4-bit binary up / down counter, UD high = up, count enable ENBAR low
.SUBCKT UDCNT UD ENBAR CLK QA QB QC QD
BU U 0 V = V(UD) > 2.5 ? 1 : 0
BE E 0 V = V(ENBAR) < 2.5 ? 1 : 0
BT0 T0 0 V = V(E) > 0.5 ? 1 : 0
BT1 T1 0 V = V(E) > 0.5 && (V(U) > 0.5 ? (V(QA) > 2.5) : !(V(QA) > 2.5)) ? 1 : 0
BT2 T2 0 V = V(E) > 0.5 && (V(U) > 0.5 ? ((V(QA) > 2.5) && (V(QB) > 2.5)) : (!(V(QA) > 2.5) && !(V(QB) > 2.5))) ? 1 : 0
BT3 T3 0 V = V(E) > 0.5 && (V(U) > 0.5 ? ((V(QA) > 2.5) && (V(QB) > 2.5) && (V(QC) > 2.5)) : (!(V(QA) > 2.5) && !(V(QB) > 2.5) && !(V(QC) > 2.5))) ? 1 : 0
BD0 D0 0 V = ((V(QA) > 2.5) != (V(T0) > 0.5)) ? 5 : 0
BD1 D1 0 V = ((V(QB) > 2.5) != (V(T1) > 0.5)) ? 5 : 0
BD2 D2 0 V = ((V(QC) > 2.5) != (V(T2) > 0.5)) ? 5 : 0
BD3 D3 0 V = ((V(QD) > 2.5) != (V(T3) > 0.5)) ? 5 : 0
X0 D0 CLK QA N0 MYDFF
X1 D1 CLK QB N1 MYDFF
X2 D2 CLK QC N2 MYDFF
X3 D3 CLK QD N3 MYDFF
.ENDS UDCNT
* 4-bit shift register, two serial inputs ANDed, synchronous clear (CLRBAR low)
.SUBCKT SR4 A B CLRBAR CLK QA QB QC QD
BD0 D0 0 V = (V(CLRBAR) > 2.5 && V(A) > 2.5 && V(B) > 2.5) ? 5 : 0
BD1 D1 0 V = (V(CLRBAR) > 2.5 && V(QA) > 2.5) ? 5 : 0
BD2 D2 0 V = (V(CLRBAR) > 2.5 && V(QB) > 2.5) ? 5 : 0
BD3 D3 0 V = (V(CLRBAR) > 2.5 && V(QC) > 2.5) ? 5 : 0
X0 D0 CLK QA N0 MYDFF
X1 D1 CLK QB N1 MYDFF
X2 D2 CLK QC N2 MYDFF
X3 D3 CLK QD N3 MYDFF
.ENDS SR4
* the same flip-flop with a buffered master: the slave charges to a full level instead of sharing charge with the master (stored bits stay away from the threshold)
.SUBCKT MYDFF2 D CLK Q QN
BCN CLKN 0 V = V(CLK) < 2.0 ? 5 : 0
S1 D M CLKN 0 SWM
CM M 0 1p
BMB MB 0 V = V(M) > 2.5 ? 5 : 0
S2 MB S CLK 0 SWH
CS S 0 1p
BQ Q 0 V = V(S) > 2.5 ? 5 : 0
BQN QN 0 V = V(S) > 2.5 ? 0 : 5
.ENDS MYDFF2
* 4-bit shift register (synchronous clear SRCLRBAR) with an output storage register on RCLK and the last stage as QS (595-like)
.SUBCKT SRL4 SER SRCLRBAR SRCLK RCLK QA QB QC QD QS
BD0 D0 0 V = (V(SRCLRBAR) > 2.5 && V(SER) > 2.5) ? 5 : 0
BD1 D1 0 V = (V(SRCLRBAR) > 2.5 && V(S0) > 2.5) ? 5 : 0
BD2 D2 0 V = (V(SRCLRBAR) > 2.5 && V(S1) > 2.5) ? 5 : 0
BD3 D3 0 V = (V(SRCLRBAR) > 2.5 && V(S2) > 2.5) ? 5 : 0
X0 D0 SRCLK S0 N0 MYDFF2
X1 D1 SRCLK S1 N1 MYDFF2
X2 D2 SRCLK S2 N2 MYDFF2
X3 D3 SRCLK QS N3 MYDFF2
X4 S0 RCLK QA M0 MYDFF2
X5 S1 RCLK QB M1 MYDFF2
X6 S2 RCLK QC M2 MYDFF2
X7 QS RCLK QD M3 MYDFF2
.ENDS SRL4
";

    #[test]
    fn worker_maps_decade_up_down_counters_and_shift_registers_through_ngspice() {
        bs_ngspice::require_ngspice!();
        let dir = std::env::temp_dir().join(format!("bs-equiv-reg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("r.lib");
        std::fs::write(&file, REG_LIB).unwrap();
        let line_of = |name: &str| REG_LIB.lines().position(|l| l.to_ascii_uppercase().starts_with(&format!(".SUBCKT {name} "))).unwrap() + 1;
        let mut w = crate::equiv::EquivWorker::new(vec![]);
        let job = |name: &str| EquivJob { id: name.into(), mpn: name.into(), kind: "other".into(), path: file.clone(), line: line_of(name), native_only: false, mode: "multi".into() };
        // decade counter, synchronous clear, carry pin left open: cnt4_clr with mod 10
        let o = w.run(&job("DECCNT"));
        assert_eq!((o.status.as_str(), o.family.as_str()), ("fit", "seq"), "{} {}", o.reason, o.how);
        let e = o.equiv.as_ref().unwrap();
        assert_eq!((e["variant"].as_str(), &e["pins"], e["p"]["mod"].as_u64(), e["p"]["sclr"].as_u64()), (Some("cnt4_clr"), &json!([1, 0, 2, 3, 4, 5]), Some(10), Some(1)), "{e} {}", o.how);
        assert!(o.how.contains("decade") && o.detail.contains("RCO") && how_problems(&o.how).is_empty(), "{} | {}", o.how, o.detail);
        // counts on the falling edge of its clock: the sample between the two edges of the clock pulse tells it from a rising-edge counter
        let o = w.run(&job("FALLCNT"));
        assert_eq!((o.status.as_str(), o.family.as_str()), ("fit", "seq"), "{} {}", o.reason, o.how);
        let e = o.equiv.as_ref().unwrap();
        assert_eq!((e["variant"].as_str(), e["p"]["neg"].as_u64(), e["p"]["sclr"].as_u64()), (Some("cnt3_clr"), Some(1), Some(1)), "{e} {}", o.how);
        // up / down binary counter with an active-low enable
        let o = w.run(&job("UDCNT"));
        assert_eq!((o.status.as_str(), o.family.as_str()), ("fit", "seq"), "{} {}", o.reason, o.how);
        let e = o.equiv.as_ref().unwrap();
        assert_eq!((e["variant"].as_str(), &e["pins"], e["p"]["inv"].as_u64()), (Some("cnt4_ud_en"), &json!([2, 0, 1, 3, 4, 5, 6]), Some(2)), "{e} {}", o.how);
        // shift register with two serial inputs and a synchronous active-low clear
        let o = w.run(&job("SR4"));
        assert_eq!((o.status.as_str(), o.family.as_str()), ("fit", "seq"), "{} {}", o.reason, o.how);
        let e = o.equiv.as_ref().unwrap();
        assert_eq!((e["variant"].as_str(), &e["pins"], e["p"]["inv"].as_u64(), e["p"]["sclr"].as_u64()), (Some("sr4_ser2_clr"), &json!([3, 0, 1, 2, 4, 5, 6, 7]), Some(2), Some(1)), "{e} {}", o.how);
        // shift register with a storage register on its outputs (595-like): the outputs wait for RCLK, QS is the last stage
        let o = w.run(&job("SRL4"));
        assert_eq!((o.status.as_str(), o.family.as_str()), ("fit", "seq"), "{} {}", o.reason, o.how);
        let e = o.equiv.as_ref().unwrap();
        assert_eq!((e["variant"].as_str(), &e["pins"], e["p"]["inv"].as_u64()), (Some("sr4_clr_lat_qs"), &json!([2, 0, 1, 3, 4, 5, 6, 7, 8]), Some(2)), "{e} {}", o.how);
        assert!(o.how.contains("storage register"), "{}", o.how);
        std::fs::remove_dir_all(&dir).ok();
    }
}

#[cfg(test)]
mod how_text_tests {
    use super::*;

    #[test]
    fn user_text_reads_in_the_rule_order() {
        let mut t = HowText::datasheet("LM5101A", "ti/LM5101A.md", &[1, 5]);
        t.figure("threshold 1.8 V").figure("hysteresis 50 mV").figure("delay 17 ns");
        t.assumed("quiescent current 50 uA").assumed("rise time 1 ms");
        t.not_modelled("current limit 1 A");
        let h = t.how();
        assert_eq!(
            h,
            "Built from the datasheet, p. 1 and 5. Threshold 1.8 V, hysteresis 50 mV, delay 17 ns. Assumed: quiescent current 50 uA, rise time 1 ms. Not modelled: current limit 1 A."
        );
        assert!(how_problems(&h).is_empty(), "{:?}", how_problems(&h));
        assert!(h.chars().count() <= HOW_MAX);
    }

    #[test]
    fn a_foreign_document_is_named_and_pages_read_as_a_list() {
        let t = HowText::datasheet("LM5100B", "ti/LM5100A.md", &[1, 3, 6]);
        assert_eq!(t.source, "Built from the LM5100A datasheet, p. 1, 3 and 6");
        let own = HowText::datasheet("TPS78342_TRANS", "ti/TPS78342.md", &[2, 5, 6]);
        assert_eq!(own.source, "Built from the datasheet, p. 2 and 5-6");
        let pair = HowText::datasheet("X", "ti/X.md", &[5, 6]);
        assert_eq!(pair.source, "Built from the datasheet, p. 5-6");
        let range = HowText::datasheet("X", "ti/X.md", &[2, 3, 4, 5]);
        assert_eq!(range.source, "Built from the datasheet, p. 2-5");
        let plain = HowText::datasheet("X", "ti/X.md", &[]);
        assert_eq!(plain.source, "Built from the datasheet");
    }

    #[test]
    fn too_long_text_leaves_trailing_parts_out_and_never_exceeds_the_limit() {
        // the five figures and the assumed figure stay; the trailing not-modelled item is left out (it stays in detail)
        let mut t = HowText::datasheet("LM5100B", "ti/LM5100B.md", &[1]);
        for i in 0..8 {
            t.figure(format!("key figure {i} is 1.5 V at 25 C"));
        }
        t.assumed("quiescent current 50 uA");
        t.not_modelled("current limit 1 A");
        let h = t.how();
        assert!(h.chars().count() <= HOW_MAX, "{} ({})", h, h.chars().count());
        assert!(h.contains("key figure 4"), "at most five figures, the fifth still fits: {h}");
        assert!(!h.contains("key figure 5"), "at most five figures: {h}");
        assert!(h.contains("Assumed: quiescent current 50 uA."), "the assumed figure stays: {h}");
        assert!(!h.contains("Not modelled:"), "the trailing not-modelled item is left out: {h}");
        assert!(how_problems(&h).is_empty(), "{:?}", how_problems(&h));
        // with longer figures the trailing key figure is left out as well
        let mut t = HowText::datasheet("LM5100B", "ti/LM5100B.md", &[1]);
        for i in 0..8 {
            t.figure(format!("a rather long key figure number {i} that says 1.5 V"));
        }
        let h = t.how();
        assert!(h.chars().count() <= HOW_MAX, "{} ({})", h, h.chars().count());
        assert!(!h.contains("figure number 4"), "a trailing key figure is left out: {h}");
        assert!(h.contains("key figure number 3"), "the earlier figures stay: {h}");
        assert!(how_problems(&h).is_empty(), "{:?}", how_problems(&h));
    }

    #[test]
    fn the_rule_checker_reports_what_a_user_text_must_not_say() {
        for bad in [
            "built from datasheet values (ti/X.md p. 1): residual 0",
            "the block default x",
            "the md gives no usable typical",
            "pins [A, B]",
            "a; b",
            "V5 limit",
            "vth 1.8 V",
            "vdd_uvlo 4 V",
            "k_ilim 18000",
            "BRIEF-V130",
            "k_ilim = 18000",
        ] {
            assert!(!how_problems(bad).is_empty(), "{bad} must be reported");
        }
        // pin names (upper-case with an underscore), datasheet labels and figure words are allowed
        for good in [
            "Built from the datasheet, p. 1. Threshold 1.8 V, hysteresis 50 mV, delay 17 ns. PSRR 66 dB. Not modelled: IN_B, OUT_S, GND_S.",
            "Built from the datasheet, p. 1. On-resistance 23 mOhm at 10 V, quiescent current 420 nA. Assumed: capacitance 0. Not modelled: body diode.",
        ] {
            assert!(how_problems(good).is_empty(), "{good}: {:?}", how_problems(good));
        }
    }
}
