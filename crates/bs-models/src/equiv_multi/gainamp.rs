//! Gain stages (`gainamp`): instrumentation amplifiers, difference amplifiers, current-sense and other fixed-gain
//! amplifiers. The op-amp family leaves them because their open-loop gain is their own small, exact gain.
//!
//! The part is read on a bench of its own: the gain from each input, the response to every reference pin, the input
//! conductances, a gain-setting resistor between the two gain pins, common-mode gain, bandwidth, slew, output swing,
//! output current, offset and supply current. The live record is a composite of engine parts:
//!
//! - **gain pins** (AD620, INA128): the three-op-amp circuit. Two input op-amps with the internal gain resistors
//!   (`1 + 2 RF / RG`), their own bandwidth, then the difference stage.
//! - **resistor inputs** (INA105, AD8276): four resistors around an op-amp, on the part's own sense and reference pins.
//! - **its own feedback resistors** (CLC407, THS4302: gain G from one input, -(G - 1) from the other): two resistors around
//!   an op-amp.
//! - **high-impedance inputs**: a voltage-controlled source with the measured gain.
//!
//! The output stage is always an engine op-amp, so rails, slew, output current and supply current come from it. The
//! record runs the same benches in the live engine, bandwidth, slew and swing are corrected on that reading, and the
//! errors are taken from it.
//!
//! Limits: gain 1 %, gain with a gain resistor 2 %, reference response 1 %, bandwidth 10 %, slew 15 %, output swing 5 % of
//! the supply, supply current 20 %, offset 0.5 mV at the input plus 5 mV at the output.

use crate::bench::{Ana, Bench, Class, El, Src};
use crate::equiv::{EquivJob, EquivOut};
use crate::ic;
use crate::ng::{NgFail, Plot, Worked};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::Duration;

use super::family::Family;
use super::opamp::{fmt_si, sig, worst_key};
use super::{HowText, PinRig};

pub struct GainAmpFamily;

/// Largest gain a stage may read; above it the part is an op-amp in open loop.
const MAX_GAIN: f64 = 3000.0;
const MIN_GAIN: f64 = 0.09;
/// Load of every bench (ohm, to ground).
const RL: f64 = 10e3;
/// The light load that tells a voltage output from a current one. INA188 stops ngspice at 1 Mohm.
const LIGHT: f64 = 100e3;
/// Gain resistors tried between two pins (ohm).
const RGS: [f64; 2] = [10e3, 1e3];
/// Gain resistor of the first readings on a part that has no gain without one (AMP04: 100 kohm / RG).
const RG0: f64 = 100e3;
/// The circuit ground among a record's nodes, until the number of internal nodes is known.
const GND: usize = usize::MAX;

impl Family for GainAmpFamily {
    fn name(&self) -> &'static str {
        "gainamp"
    }

    fn applies(&self, job: &EquivJob, pins: &[String]) -> bool {
        (job.kind == "opamp" || job.mode == "opamp") && (5..=16).contains(&pins.len())
    }

    fn fit(&self, job: &EquivJob, rig: &mut PinRig, pins: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
        let saved = rig.timeout;
        rig.timeout = saved.min(Duration::from_secs(12));
        let r = fit(job, rig, pins, why);
        rig.timeout = saved;
        match r {
            // a bench that stopped ngspice: the next family gets its turn
            Err(e) if e.fatal || e.kind == "timeout" => {
                *why = Some(format!("gainamp-bench: {}", e.message.chars().take(140).collect::<String>()));
                Ok(None)
            }
            other => other,
        }
    }

    fn yields_to_network(&self) -> bool {
        true
    }
}

// ------------------------------------------------------------------------------------------------------ the stage

/// The part's pins and the supply it was read on. `roles`: inp, inn, out, vp, vn, gnd, en, ref, sense, rg, x.
#[derive(Clone, Debug)]
struct Stage {
    roles: Vec<&'static str>,
    vp: f64,
    vn: f64,
    /// the gain resistor of every bench, on a part without gain when its pins are open
    rg0: Option<f64>,
}

/// What a bench drives: input levels against mid-supply, reference level, gain resistor, load, and the supplies' offset.
#[derive(Clone, Debug)]
struct Drive {
    p: Src,
    n: Src,
    vref: Vec<Src>,
    rg: Option<f64>,
    rl: f64,
    dvp: f64,
    dvn: f64,
}

impl Stage {
    fn mid(&self) -> f64 {
        0.5 * (self.vp + self.vn)
    }
    fn pin(&self, r: &str) -> Option<usize> {
        self.roles.iter().position(|x| *x == r)
    }
    fn all(&self, r: &str) -> Vec<usize> {
        (0..self.roles.len()).filter(|&i| self.roles[i] == r).collect()
    }
    fn drive(&self) -> Drive {
        let c = self.mid();
        Drive { p: Src::Dc(c), n: Src::Dc(c), vref: vec![Src::Dc(c); self.all("ref").len()], rg: self.rg0, rl: RL, dvp: 0.0, dvn: 0.0 }
    }
    fn bench(&self, name: &str, d: &Drive, ana: Ana) -> Bench {
        let v = |name: &str, p: &str, src: Src| El::V { name: name.into(), p: p.into(), n: "0".into(), src };
        let mut els = vec![v("VP", "bsvp", Src::Dc(self.vp + d.dvp)), v("VINP", "bsinp", d.p.clone()), v("VINN", "bsinn", d.n.clone())];
        if self.vn != 0.0 {
            els.push(v("VN", "bsvn", Src::Dc(self.vn + d.dvn)));
        }
        els.push(El::R { name: "RL".into(), a: "bsout".into(), b: "0".into(), r: d.rl });
        let (mut nodes, mut nref, mut nrg) = (vec![], 0, 0);
        for (i, r) in self.roles.iter().enumerate() {
            nodes.push(match *r {
                "inp" => "bsinp".to_string(),
                "inn" => "bsinn".into(),
                "out" | "sense" => "bsout".into(),
                "vp" | "en" => "bsvp".into(),
                "vn" if self.vn == 0.0 => "0".into(),
                "vn" => "bsvn".into(),
                "gnd" => "0".into(),
                "ref" => {
                    let n = format!("bsref{nref}");
                    els.push(v(&format!("VREF{nref}"), &n, d.vref[nref].clone()));
                    nref += 1;
                    n
                }
                "rg" => {
                    nrg += 1;
                    format!("bsrg{nrg}")
                }
                _ => {
                    let n = format!("bsx{i}");
                    els.push(El::R { name: format!("RX{i}"), a: n.clone(), b: "0".into(), r: 1e8 });
                    n
                }
            });
        }
        if let (Some(r), 2) = (d.rg, nrg) {
            els.push(El::R { name: "RG".into(), a: "bsrg1".into(), b: "bsrg2".into(), r });
        }
        els.push(El::Dut { nodes });
        Bench { name: name.into(), els, ana, reltol: 1e-3 }
    }
}

/// Where a bench runs: the vendor's model in ngspice, or a record in the live engine.
pub(super) enum Dut<'a, 'b> {
    Vendor(&'a mut PinRig<'b>),
    Record(&'a Value),
}

impl Dut<'_, '_> {
    /// The plot of a bench; `None` when it does not run (a fatal failure or a timeout ends the part).
    pub(super) fn run(&mut self, b: &Bench) -> Result<Option<Plot>, NgFail> {
        match self {
            Dut::Vendor(rig) => match super::opamp::run_bench(rig, b) {
                Ok(p) => Ok(Some(p)),
                Err(e) if e.fatal || e.kind == "timeout" => {
                    ic::opamp_debug(&format!("gainamp bench {} stopped ngspice: {:?} {:?}", b.name, b.ana, b.els.iter().filter(|e| !matches!(e, El::Dut { .. })).collect::<Vec<_>>()));
                    Err(e)
                }
                Err(_) => Ok(None),
            },
            Dut::Record(eq) => match ic::engine_record_bench(b, eq) {
                Ok(p) => Ok(p),
                Err(e) => {
                    ic::opamp_debug(&format!("gainamp record: {e}"));
                    Ok(None)
                }
            },
        }
    }
}

/// Slope of `y` over `x` and its value at the centre, when it is a straight line (3 % of the span).
pub(super) fn line(x: &[f64], y: &[f64]) -> Option<(f64, f64)> {
    let n = x.len();
    if n < 3 || y.len() != n || y.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let s = (y[n - 1] - y[0]) / (x[n - 1] - x[0]);
    let bend = (0..n).map(|k| (y[k] - y[0] - s * (x[k] - x[0])).abs()).fold(0.0, f64::max);
    if bend > 0.03 * (y[n - 1] - y[0]).abs() + 1e-6 {
        return None;
    }
    let c = 0.5 * (x[0] + x[n - 1]);
    let k = (0..n).min_by(|&a, &b| (x[a] - c).abs().total_cmp(&(x[b] - c).abs()))?;
    Some((s, y[k]))
}

/// Which source a small sweep moves.
#[derive(Clone, Copy, PartialEq)]
enum Sweep {
    InP,
    InN,
    Ref(usize),
}

/// A sweep of one source by ±`dv` around its level: (output slope, output at the centre, plot).
fn small(dut: &mut Dut, st: &Stage, d: &Drive, what: Sweep, dv: f64) -> Result<Option<(f64, f64, Plot)>, NgFail> {
    let (src, at) = match what {
        Sweep::InP => ("VINP".to_string(), &d.p),
        Sweep::InN => ("VINN".to_string(), &d.n),
        Sweep::Ref(k) => (format!("VREF{k}"), &d.vref[k]),
    };
    let Src::Dc(at) = *at else { return Ok(None) };
    let b = st.bench("gain", d, Ana::Dc { src, start: at - dv, stop: at + dv, step: dv / 4.0 });
    let Some(p) = dut.run(&b)? else { return Ok(None) };
    let Some(vo) = p.get("v(bsout)") else { return Ok(None) };
    let Some((s, c)) = line(&p.x, vo) else { return Ok(None) };
    // the ends just at a rail pass the 3 % of a straight line and take 7 % off the gain (INA122 with 10 kohm: 23.3 for 25)
    let n = vo.len();
    if n >= 9 && dv > DVS[3] && ((vo[n - 3] - vo[2]) / (p.x[n - 3] - p.x[2]) / s - 1.0).abs() > 0.01 {
        return Ok(None);
    }
    // the output must stay clear of the rails
    let edge = 0.02 * (st.vp - st.vn);
    if vo.iter().any(|v| *v > st.vp - edge || *v < st.vn + 0.2 * edge) {
        return Ok(None);
    }
    Ok(Some((s, c, p)))
}

const DVS: [f64; 4] = [0.2, 0.02, 2e-3, 2e-4];

/// The gain from the two inputs (non-inverting, inverting, output at the centre, the sweep used), read on the widest
/// sweep that stays straight.
fn gains(dut: &mut Dut, st: &Stage, d: &Drive) -> Result<Option<(f64, f64, f64, f64)>, NgFail> {
    gains_at(dut, st, d, 0.0)
}

/// [`gains`] of a stage whose gain is about `g`: no sweep that takes the output past the supply (INA828 with 1 kohm stops ngspice there).
fn gains_at(dut: &mut Dut, st: &Stage, d: &Drive, g: f64) -> Result<Option<(f64, f64, f64, f64)>, NgFail> {
    for dv in DVS.into_iter().filter(|dv| dv * g < 0.5 * (st.vp - st.vn)) {
        let Some((gp, c, _)) = small(dut, st, d, Sweep::InP, dv)? else { continue };
        if gp.abs() < MIN_GAIN {
            return Ok(None);
        }
        let Some((gn, _, _)) = small(dut, st, d, Sweep::InN, dv)? else { continue };
        return Ok(Some((gp, gn, c, dv)));
    }
    Ok(None)
}

/// A differential pair: equal and opposite gains, below the gain of an op-amp. Or an amplifier with its own feedback
/// resistors ([`own_feedback`]).
fn is_stage(gp: f64, gn: f64) -> bool {
    gp > 0.0 && gn < 0.0 && (MIN_GAIN..MAX_GAIN).contains(&gp) && ((gp + gn).abs() < 0.1 * gp || own_feedback(gp, gn))
}

/// The unassigned pin that switches the gain (AD8250: A0, A1 give 1, 2, 5 or 10), with the gain it gives at a supply level.
/// One fixed gain is no model of such a part. A shutdown pin only stops the stage and is not named here.
fn gain_pin(rig: &mut PinRig, st: &Stage, g: f64) -> Result<Option<(usize, f64)>, NgFail> {
    for (i, r) in st.roles.iter().enumerate() {
        if !matches!(*r, "x" | "rg") {
            continue;
        }
        for level in ["en", "vn"] {
            let mut s = st.clone();
            s.roles[i] = level;
            if let Some((gp, gn, _, _)) = gains(&mut Dut::Vendor(rig), &s, &s.drive())? {
                if is_stage(gp, gn) && !(0.8..1.25).contains(&(0.5 * (gp - gn) / g)) {
                    return Ok(Some((i, 0.5 * (gp - gn))));
                }
            }
        }
    }
    Ok(None)
}

/// A part that shows a gain without being a voltage amplifier: a transconductance amplifier's output current, or an
/// output that hardly moves because a pin of the part is open (LM13600 without its bias current: 37 mV).
fn no_stage(m: &Read, st: &Stage) -> Option<String> {
    let span = st.vp - st.vn;
    // CLC404 without feedback: the output sits 1.1 V above the negative supply and moves with it. A current-sense
    // amplifier's output rests on its ground pin.
    for (k, rail, name) in [(m.kn, st.vn, "negative"), (m.kp, st.vp, "positive")] {
        if m.refs.is_empty() && (k - 1.0).abs() < 0.05 && (m.out0 - rail).abs() > 0.02 * span {
            return Some(format!("gainamp-rail: the output rests {} from the {name} supply and moves with it; no gain stage", fmt_si((m.out0 - rail).abs(), "V")));
        }
    }
    if (m.light - 1.0).abs() > 0.05 {
        return Some(format!("gainamp-load: the gain is {:.2} times as large into 100 kohm: not a voltage output; no gain stage", m.light));
    }
    let swing = m.hi? - m.lo?;
    (swing < 0.1 * span).then(|| format!("gainamp-swing: the output moves {} only; no gain stage", fmt_si(swing, "V")))
}

/// A current-feedback amplifier's open loop reads as a stage (THS6222: 495 V/V to 12 MHz). A fixed gain that high is a
/// current-sense amplifier's, with tens of MHz of gain-bandwidth (INA212: 1000 V/V to 4 kHz), or a gain series' own
/// (INA848: 2000 V/V to 2.8 MHz).
fn is_open_loop(mpn: &str, g: f64, f3: f64) -> bool {
    g > 50.0 && g * f3 > 500e6 && !ic::gain::is_gain_series(mpn)
}

/// Gain G from the non-inverting input and -(G - 1) from the inverting one, which is a resistor to the summing node.
fn own_feedback(gp: f64, gn: f64) -> bool {
    (1.2..100.0).contains(&gp) && (gp + gn - 1.0).abs() < 0.02 * gp && (gp + gn).abs() > 0.03 * gp
}

/// Role of a pin its name gives beyond the five core roles.
fn named_role(n: &str) -> Option<&'static str> {
    let k: String = n.to_ascii_lowercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    if k.starts_with("rg") || k == "gs" {
        Some("rg")
    } else if k.contains("ref") {
        Some("ref")
    } else if k.contains("sense") || k == "sns" || k == "fb" {
        Some("sense")
    } else {
        None
    }
}

/// Finds the stage: the pin orders of the header and the names, and for a pin without a name open, a reference or the
/// output's sense line, fewest first. A reference must move the output one for one.
fn find_stage(job: &EquivJob, rig: &mut PinRig, pins: &[String], t0: Worked) -> Result<Option<Stage>, NgFail> {
    let header = ic::header_comments_at(&job.path, job.line);
    let body = ic::body_comments_at(&job.path, job.line);
    let mut cands: Vec<Vec<&'static str>> = vec![];
    // the pins a header names keep their roles: CLC404's supply pin as the output shows a gain of 32
    let stated = ic::stated_pin_roles(&header, pins, Class::Opamp);
    for c in ic::role_candidates_from_text(&job.mpn, Class::Opamp, pins, &header, &body) {
        if stated.as_ref().map_or(true, |s| super::opamp::roles_agree(s, &c)) && ["inp", "inn", "out", "vp", "vn"].iter().all(|r| c.contains(r)) && !cands.contains(&c) {
            cands.push(c);
        }
    }
    let names = ic::effective_pin_names(&job.mpn, pins, Class::Opamp).unwrap_or_else(|| pins.to_vec());
    let mut fallback: Option<Stage> = None;
    for (vp, vn) in ic::opamp_supply_order(&job.mpn, &header).into_iter().take(4) {
        for c in cands.iter().take(4) {
            let mut roles = c.clone();
            for (i, r) in roles.iter_mut().enumerate() {
                if matches!(*r, "x" | "fb") {
                    *r = named_role(&names[i]).unwrap_or("x");
                }
            }
            let free: Vec<usize> = (0..roles.len()).filter(|&i| roles[i] == "x").take(3).collect();
            let mut tries: Vec<Vec<usize>> = (0..3usize.pow(free.len() as u32)).map(|k| (0..free.len()).map(|j| k / 3usize.pow(j as u32) % 3).collect()).collect();
            tries.sort_by_key(|t| t.iter().filter(|&&x| x != 0).count());
            for t in tries {
                if t0.elapsed() > Duration::from_secs(60) || rig.dead {
                    return Ok(fallback);
                }
                let mut st = Stage { roles: roles.clone(), vp, vn, rg0: None };
                for (j, &i) in free.iter().enumerate() {
                    st.roles[i] = ["x", "ref", "sense"][t[j]];
                }
                let d = st.drive();
                let mut dut = Dut::Vendor(rig);
                let Some((gp, gn, _, dv)) = gains(&mut dut, &st, &d)? else { continue };
                if !is_stage(gp, gn) {
                    continue;
                }
                let refs = st.all("ref").len();
                let mut sum = 0.0;
                for k in 0..refs {
                    sum += small(&mut dut, &st, &d, Sweep::Ref(k), (dv * gp).clamp(0.01, 0.2))?.map_or(0.0, |r| r.0);
                }
                ic::opamp_debug(&format!("gainamp {}: {:?} on {vp}/{vn}: gain {gp:.4} / {gn:.4}, reference {sum:.4}", job.mpn, st.roles));
                if refs > 0 && (sum - 1.0).abs() < 0.03 {
                    return Ok(Some(st));
                }
                // two gains of its own feedback resistors: no reference to look for, and OPA693 stops ngspice with a level on its last pin
                if refs == 0 && own_feedback(gp, gn) {
                    return Ok(Some(st));
                }
                if refs == 0 && fallback.is_none() {
                    fallback = Some(st);
                }
            }
            if fallback.is_some() && free.is_empty() {
                return Ok(fallback);
            }
        }
        if fallback.is_some() {
            return Ok(fallback);
        }
    }
    // no gain without a gain resistor (AMP04)
    for (vp, vn) in ic::opamp_supply_order(&job.mpn, &header).into_iter().take(2) {
        for c in cands.iter().take(2) {
            if t0.elapsed() > Duration::from_secs(60) || rig.dead {
                return Ok(None);
            }
            let st = Stage { roles: c.iter().map(|r| if *r == "fb" { "x" } else { *r }).collect(), vp, vn, rg0: Some(RG0) };
            if let Some(s) = resistor_stage(rig, &st)? {
                ic::opamp_debug(&format!("gainamp {}: {:?} on {vp}/{vn}: a gain with {RG0} ohm only", job.mpn, s.roles));
                return Ok(Some(s));
            }
        }
    }
    Ok(None)
}

/// A stage that needs its gain resistor: `RG0` between two of the free pins gives equal and opposite gains, and the
/// output rests on another one, the reference, where there is one.
fn resistor_stage(rig: &mut PinRig, st: &Stage) -> Result<Option<Stage>, NgFail> {
    let free = st.all("x");
    if !(2..=4).contains(&free.len()) {
        return Ok(None);
    }
    for (a, &i) in free.iter().enumerate() {
        for &j in &free[a + 1..] {
            let mut s = st.clone();
            (s.roles[i], s.roles[j]) = ("rg", "rg");
            let refs: Vec<Option<usize>> = free.iter().filter(|&&k| k != i && k != j).map(|&k| Some(k)).chain([None]).collect();
            for r in refs {
                let mut s = s.clone();
                if let Some(k) = r {
                    s.roles[k] = "ref";
                }
                let d = s.drive();
                let mut dut = Dut::Vendor(rig);
                let Some((gp, gn, _, dv)) = gains(&mut dut, &s, &d)? else { continue };
                if !is_stage(gp, gn) {
                    continue;
                }
                if r.is_some() && !small(&mut dut, &s, &d, Sweep::Ref(0), (dv * gp).clamp(0.01, 0.2))?.is_some_and(|x| (x.0 - 1.0).abs() < 0.03) {
                    continue;
                }
                return Ok(Some(s));
            }
        }
    }
    Ok(None)
}

/// The two pins that set the gain with a resistor, among the pins without a role: 10 kohm between them changes the gain.
fn find_rg(rig: &mut PinRig, st: &Stage, g0: f64) -> Result<Option<Stage>, NgFail> {
    let free = st.all("x");
    for (a, &i) in free.iter().enumerate() {
        for &j in &free[a + 1..] {
            let mut s = st.clone();
            s.roles[i] = "rg";
            s.roles[j] = "rg";
            let mut d = s.drive();
            d.rg = Some(RGS[0]);
            let mut dut = Dut::Vendor(rig);
            if let Some((gp, gn, _, _)) = gains(&mut dut, &s, &d)? {
                if is_stage(gp, gn) && gp > 1.1 * g0 {
                    return Ok(Some(s));
                }
            }
        }
    }
    Ok(None)
}

// ------------------------------------------------------------------------------------------------------ measurement

/// The figures of a stage. `g`: difference gain, half of `gp - gn` (the gains of the two inputs); `cm`: common-mode gain; `refs`: response to each reference pin; `kp` / `kn`:
/// response to the supplies; `out0`: output with the inputs and references at mid-supply.
#[derive(Clone, Debug, Default)]
struct Read {
    g: f64,
    gp: f64,
    gn: f64,
    cm: f64,
    refs: Vec<f64>,
    kp: f64,
    kn: f64,
    out0: f64,
    /// d i(in+) / d v(in+), d i(in-) / d v(in-), d i(in-) / d v(in+) (S)
    y: [f64; 3],
    /// input bias currents at mid-supply (A, into the pins)
    ib: [f64; 2],
    iq: Option<f64>,
    f3: Option<f64>,
    slew: Option<f64>,
    hi: Option<f64>,
    lo: Option<f64>,
    isc: Option<f64>,
    /// the swing was read with the inputs less far apart, inside their own range
    near: bool,
    /// gain with a load of [`LIGHT`] over the gain with `RL`
    light: f64,
    /// gain (and bandwidth) with each resistor of `RGS`
    rg: Vec<(f64, Option<f64>)>,
    /// the gain resistor of the other figures ([`Stage::rg0`])
    rg0: Option<f64>,
}

pub(super) fn at_center(p: &Plot, k: &str) -> Option<f64> {
    p.get(k).and_then(|v| v.get(v.len() / 2)).copied()
}

/// First frequency 3 dB below the low-frequency gain.
fn f3db(p: &Plot) -> Option<f64> {
    let v = p.cget("v(bsout)")?;
    let m: Vec<f64> = v.iter().map(|c| c.0.hypot(c.1)).collect();
    let lim = m[0] * std::f64::consts::FRAC_1_SQRT_2;
    let i = m.iter().position(|x| *x < lim).filter(|i| *i > 0)?;
    let t = (m[i - 1] / lim).ln() / (m[i - 1] / m[i]).ln();
    Some(p.x[i - 1] * (p.x[i] / p.x[i - 1]).powf(t))
}

fn bandwidth(dut: &mut Dut, st: &Stage, rg: Option<f64>) -> Result<Option<f64>, NgFail> {
    let mut d = st.drive();
    d.p = Src::Ac(st.mid());
    d.rg = rg.or(st.rg0);
    Ok(dut.run(&st.bench("ac", &d, Ana::Ac { f1: 1.0, f2: 1e10, ppd: 20 }))?.and_then(|p| f3db(&p)))
}

/// Steepest straight part of a rising edge: from 30 % to 70 % of the step.
pub(super) fn edge_slew(x: &[f64], y: &[f64]) -> Option<f64> {
    let (a, b) = (*y.first()?, *y.last()?);
    let cross = |l: f64| -> Option<f64> {
        let k = y.iter().position(|v| (*v - l) * (b - a).signum() >= 0.0).filter(|k| *k > 0)?;
        Some(x[k - 1] + (x[k] - x[k - 1]) * (l - y[k - 1]) / (y[k] - y[k - 1]))
    };
    let (t1, t2) = (cross(a + 0.3 * (b - a))?, cross(a + 0.7 * (b - a))?);
    (t2 > t1).then(|| 0.4 * (b - a).abs() / (t2 - t1))
}

/// The output with the inputs `2 a` apart, or one input `a` from the middle, into the load `rl`: up for `s` = 1, down for -1.
fn swing(dut: &mut Dut, st: &Stage, s: f64, rl: f64, a: f64, one_sided: bool) -> Result<Option<f64>, NgFail> {
    let c = st.mid();
    let mut e = st.drive();
    if !one_sided {
        e.n = Src::Dc(c - s * a);
    }
    e.rl = rl;
    let b = st.bench("swing", &e, Ana::Dc { src: "VINP".into(), start: c - s * a, stop: c + s * a, step: s * a / 20.0 });
    Ok(dut.run(&b)?.and_then(|p| p.get("v(bsout)").and_then(|v| v.last()).copied()))
}

/// What a record without the short-circuit current says of it.
fn current_note(isc: Option<f64>) -> &'static str {
    if isc.is_none() { " Output current not measured and not limited." } else { "" }
}

/// Output current into 1 ohm, the last reading of the vendor's model: into a short INA351_G20 never ends in ngspice, and the other figures stay.
fn short_circuit(rig: &mut PinRig, st: &Stage, m: &Read) -> Result<Option<f64>, NgFail> {
    if m.hi.is_none() {
        return Ok(None);
    }
    let vs = st.vp - st.vn;
    let a = if m.near { 0.31 * vs / m.g } else { (0.65 * vs / m.g).min(0.45 * vs) };
    Ok(swing(&mut Dut::Vendor(rig), st, 1.0, 1.0, a, own_feedback(m.gp, m.gn))?.filter(|v| *v > 1e-4))
}

/// Reads every figure. `like`: the vendor's reading, whose step time the record repeats.
fn read(dut: &mut Dut, st: &Stage, like: Option<&Read>) -> Result<Option<Read>, NgFail> {
    let d = st.drive();
    let mut r = Read::default();
    let Some((gp, gn, out0, dv)) = gains(dut, st, &d)? else { return Ok(None) };
    if !is_stage(gp, gn) {
        return Ok(None);
    }
    (r.g, r.gp, r.gn, r.cm, r.out0, r.rg0) = (0.5 * (gp - gn), gp, gn, gp + gn, out0, st.rg0);
    let g = r.g;
    // input currents and the supply current
    if let Some((_, _, p)) = small(dut, st, &d, Sweep::InP, dv)? {
        let slope = |k: &str| p.get(k).and_then(|i| line(&p.x, i)).map_or(0.0, |l| -l.0);
        (r.y[0], r.y[2]) = (slope("i(vinp)"), slope("i(vinn)"));
        r.ib = [-at_center(&p, "i(vinp)").unwrap_or(0.0), -at_center(&p, "i(vinn)").unwrap_or(0.0)];
        r.iq = at_center(&p, "i(vp)").map(|i| (-i - (out0 / RL).max(0.0)).abs());
    }
    if let Some((_, _, p)) = small(dut, st, &d, Sweep::InN, dv)? {
        r.y[1] = p.get("i(vinn)").and_then(|i| line(&p.x, i)).map_or(0.0, |l| -l.0);
    }
    for k in 0..d.vref.len() {
        r.refs.push(small(dut, st, &d, Sweep::Ref(k), (dv * g).clamp(0.01, 0.2))?.map_or(0.0, |x| x.0));
    }
    // a reference inside the part: the output follows the supplies
    if (r.refs.iter().sum::<f64>() - 1.0).abs() > 0.03 && !own_feedback(gp, gn) {
        let mut e = d.clone();
        e.dvp = 0.1;
        r.kp = gains(dut, st, &e)?.map_or(0.0, |x| (x.2 - out0) / 0.1);
        if st.vn != 0.0 {
            let mut e = d.clone();
            e.dvn = 0.1;
            r.kn = gains(dut, st, &e)?.map_or(0.0, |x| (x.2 - out0) / 0.1);
        }
    }
    r.light = match like {
        Some(_) => 1.0,
        None => gains(dut, st, &Drive { rl: LIGHT, ..d.clone() })?.map_or(1.0, |x| x.0 / gp),
    };
    r.f3 = bandwidth(dut, st, None)?;
    // output swing: the inputs apart by 0.65 of the supply over the gain, each way
    let vs = st.vp - st.vn;
    let near = 0.31 * vs / g;
    let a = if like.is_some_and(|l| l.near) { near } else { (0.65 * vs / g).min(0.45 * vs) };
    // an amplifier with its own feedback is driven at one input only: OPA693 stops ngspice with both far apart
    let one_sided = own_feedback(gp, gn);
    let c = st.mid();
    let far = |dut: &mut Dut, s: f64, a: f64| swing(dut, st, s, RL, a, one_sided);
    // only where the drive takes the output past the supply
    let reach = if one_sided { a * gp } else { 2.0 * a * g };
    if reach > 0.6 * vs {
        let wide = |r: &Read| r.hi.zip(r.lo).is_some_and(|(hi, lo)| hi - lo > 0.5 * vs);
        // at a gain of 1 the inputs leave their own range before the output is at its end, and there INA188 turns over and INA1H182 stops
        // ngspice: just as far apart as the output needs
        if like.is_none() && !one_sided && 0.65 / g > 0.45 {
            (r.hi, r.lo) = (far(dut, 1.0, near)?, far(dut, -1.0, near)?);
            if wide(&r) {
                r.near = true;
            }
        }
        if !r.near {
            (r.hi, r.lo) = (far(dut, 1.0, a)?, far(dut, -1.0, a)?);
        }
    }
    // slew: a step of 0.6 of the supply at the output, long enough for the bandwidth and the slew
    let f3 = like.and_then(|l| l.f3).or(r.f3).unwrap_or(1e6);
    // a step of 0.4 where the inputs of a gain of 1 have to stay inside their range
    let part = if like.map_or(r.near, |l| l.near) { 0.2 } else { 0.3 };
    let h = (part * vs / g).min(part * vs);
    let mut e = d.clone();
    let mut t = 6.0 / f3;
    let slew_of = |dut: &mut Dut, e: &mut Drive, t: f64| -> Result<Option<(f64, f64)>, NgFail> {
        e.p = Src::Pulse { v1: c - h, v2: c + h, td: 0.05 * t, tr: 1e-3 * t, pw: 10.0 * t, per: 40.0 * t };
        let Some(p) = dut.run(&st.bench("slew", e, Ana::Tran { step: t / 400.0, stop: 1.05 * t }))? else { return Ok(None) };
        let Some(y) = p.get("v(bsout)") else { return Ok(None) };
        Ok(edge_slew(&p.x, y).map(|s| (s, y[y.len() - 1] - y[0])))
    };
    for _ in 0..4 {
        if let Some(l) = like.and_then(|l| l.slew) {
            t = t.max(2.5 * 2.0 * h * g / l);
        }
        match slew_of(dut, &mut e, t)? {
            Some((s, dy)) if dy > 0.9 * 2.0 * h * g || like.is_some() => {
                r.slew = Some(s);
                break;
            }
            // the output has not arrived yet: a longer step
            Some(_) => t *= 6.0,
            None => break,
        }
    }
    if st.all("rg").len() == 2 {
        for rg in RGS {
            let mut e = d.clone();
            e.rg = Some(rg);
            // the first gain says about what the next one is
            let about = r.rg.last().map_or(0.0, |x| g + (x.0 - g).max(0.0) * RGS[0] / rg);
            let Some((gp, gn, _, _)) = gains_at(dut, st, &e, about)? else { break };
            let f = bandwidth(dut, st, Some(rg))?;
            r.rg.push((0.5 * (gp - gn), f));
        }
    }
    Ok(Some(r))
}

// ------------------------------------------------------------------------------------------------------ the record

/// The adjustable figures of the record: bandwidth and slew of the output stage, bandwidth of the input stage, headrooms.
#[derive(Clone, Debug)]
struct Knobs {
    f: f64,
    slew: f64,
    f_in: Option<f64>,
    /// second pole of the input op-amps (Hz), where the part is wider at its lowest gain than their product allows
    f2: Option<f64>,
    /// pole of the internal gain resistors with the capacitor across each (Hz)
    fz: Option<f64>,
    hi: f64,
    lo: f64,
}

/// `G = g0 + k / RG`: (g0, k) from the open gain, or the gain with `rg0`, and the gain with the first resistor.
fn gain_law(m: &Read) -> Option<(f64, f64)> {
    let (g1, _) = m.rg.first()?;
    let open = m.rg0.map_or(0.0, |r| 1.0 / r);
    let k = (g1 - m.g) / (1.0 / RGS[0] - open);
    (k > 0.0).then_some((m.g - k * open, k))
}

/// Gain of the difference stage behind the input op-amps: the open gain, or 1 for a part without one.
fn stage_gain(m: &Read, g0: f64) -> f64 {
    if m.rg0.is_some() { 1.0 } else { g0 }
}

/// Loop gain divider of the input op-amps at the gain `g`.
fn divider(m: &Read, g: f64) -> f64 {
    match (m.rg0, gain_law(m)) {
        (Some(_), Some((g0, _))) => g - g0 + 1.0,
        _ => g / m.g,
    }
}

/// Resistor inputs: the input currents are those of four resistors around an op-amp (the inverting input sees R1 to a
/// node at the divider's voltage).
fn resistor_inputs(m: &Read) -> Option<[f64; 4]> {
    let [gp, gn, gx] = m.y;
    if gp < 5e-7 || gn < 5e-7 {
        return None;
    }
    let want = -gn * m.g / (1.0 + m.g);
    if (gx - want).abs() > 0.05 * want.abs() || (m.refs.first().copied().unwrap_or(0.0) - 1.0).abs() > 0.02 {
        return None;
    }
    let (r1, rs) = (1.0 / gn, 1.0 / gp);
    Some([r1, r1 * m.g, rs / (1.0 + m.g), rs * m.g / (1.0 + m.g)])
}

/// Bandwidth of an input op-amp (product `fin`) at the loop gain divider `n`, before an output stage of bandwidth `f`. The
/// second pole `p2` belongs to the input op-amp.
fn loop_f3(n: f64, [f, fin, p2]: [f64; 3]) -> f64 {
    let f1 = fin / n;
    crossing(f.min(f1).min(p2) * 0.1, |w| ((1.0 - w * w / (f1 * p2)).powi(2) + (w / f1).powi(2)) * (1.0 + (w / f).powi(2)) - 2.0)
}

/// The same with a capacitor across each internal gain resistor in place of the second pole (LT1167: 2.5 pF on 24.7 kohm): from the pole
/// `fz` on, the gain falls to 1.
fn cap_f3(n: f64, [f, fin, fz]: [f64; 3]) -> f64 {
    crossing(f.min(fin / n).min(fz) * 0.1, |w| {
        // gain of the resistors over n, then the loop
        let d = 1.0 + (w / fz).powi(2);
        let (a, b) = ((1.0 + (n - 1.0) / d) / n, -(n - 1.0) * (w / fz) / d / n);
        let g2 = a * a + b * b;
        let x = w * n / fin;
        let (c, e) = (1.0 - x * b, x * a);
        (c * c + e * e) / g2 * (1.0 + (w / f).powi(2)) - 2.0
    })
}

/// The lowest frequency at which `drop` turns positive, from `hi` up.
fn crossing(mut hi: f64, drop: impl Fn(f64) -> f64) -> f64 {
    while drop(hi) < 0.0 {
        hi *= 1.1;
    }
    let mut lo = hi / 1.1;
    for _ in 0..40 {
        let mid = 0.5 * (lo + hi);
        if drop(mid) < 0.0 {
            lo = mid
        } else {
            hi = mid
        }
    }
    hi
}

/// Output pole, input product and second input pole that give the bandwidths `want` (gain over the lowest gain, Hz) at
/// three gains. INA111: 4.5 MHz at a gain of 1 where the input loop rings, 1.7 MHz at 6, 0.6 MHz at 51.
fn input_loop(want: &[(f64, f64)], f3: fn(f64, [f64; 3]) -> f64) -> [f64; 3] {
    let cost = |x: [f64; 3]| -> f64 { want.iter().map(|(n, f)| (f3(*n, x.map(f64::exp)) / f).ln().powi(2)).sum() };
    let top = want.iter().map(|w| w.1).fold(0.0, f64::max).ln();
    // 1/60 of the widest bandwidth to 60 times it: a pole further out has no part in it
    let grid: Vec<f64> = (-7..=7).map(|i| top + 0.585 * i as f64).collect();
    let mut starts: Vec<([f64; 3], f64)> = vec![];
    for &a in &grid {
        for &b in &grid {
            for &c in &grid {
                starts.push(([a, b, c], cost([a, b, c])));
            }
        }
    }
    starts.sort_by(|a, b| a.1.total_cmp(&b.1));
    let refine = |mut best: ([f64; 3], f64)| {
        let mut step = 0.3;
        while step > 1e-4 {
            let from = best;
            for i in 0..27 {
                let d = [i % 3, i / 3 % 3, i / 9].map(|k| (k as f64 - 1.0) * step);
                let x = [0, 1, 2].map(|j| (from.0[j] + d[j]).clamp(grid[0], grid[14]));
                let e = cost(x);
                if e < best.1 {
                    best = (x, e);
                }
            }
            if best.1 >= from.1 {
                step *= 0.6;
            }
        }
        best
    };
    let best = starts.iter().take(12).map(|s| refine(*s)).min_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or(([top; 3], f64::INFINITY));
    best.0.map(f64::exp)
}

fn record(st: &Stage, m: &Read, k: &Knobs) -> Option<Value> {
    let n = st.roles.len();
    let (ip, im, out, vp, vn) = (st.pin("inp")?, st.pin("inn")?, st.pin("out")?, st.pin("vp")?, st.pin("vn")?);
    let refs = st.all("ref");
    let sense = st.pin("sense").unwrap_or(out);
    let mut units: Vec<Value> = vec![];
    let mut inner = 0usize;
    let mut node = || {
        inner += 1;
        n + inner - 1
    };
    let one_ref = refs.len() == 1 && (m.refs[0] - 1.0).abs() < 0.003;
    let mut stage = json!({ "gain": 1e6, "slew": sig(k.slew), "rail_hi": sig(k.hi), "rail_lo": sig(k.lo), "rout": 10.0 });
    if let Some(i) = m.iq {
        stage["iq"] = json!(sig(i));
    }
    if let Some(v) = m.isc {
        stage["isc"] = json!(sig(v));
    }
    let mid = st.mid();
    // the output with no input signal, against what the references and supplies give
    let base: f64 = m.refs.iter().sum::<f64>() * mid + m.kp * st.vp + m.kn * st.vn;
    let off = m.out0 - base;
    if own_feedback(m.gp, m.gn) && m.y[1] > 1e-7 {
        let a = node();
        let r = 1.0 / m.y[1];
        units.push(json!({ "type": "res", "p": { "r": sig6(r) }, "pins": [im, a] }));
        units.push(json!({ "type": "res", "p": { "r": sig6(-r * m.gn) }, "pins": [a, sense] }));
        stage["gbw"] = json!(sig(k.f * m.gp));
        stage["vos"] = json!(sig((m.out0 - mid) / m.gp));
        units.push(json!({ "type": "opamp", "variant": "5pin", "p": stage, "pins": [ip, a, out, vp, vn] }));
    } else if let Some([r1, r2, r3, r4]) = resistor_inputs(m).filter(|_| one_ref) {
        let (a, b) = (node(), node());
        for (r, x, y) in [(r1, im, a), (r2, a, sense), (r3, ip, b), (r4, b, refs[0])] {
            units.push(json!({ "type": "res", "p": { "r": sig6(r) }, "pins": [x, y] }));
        }
        stage["gbw"] = json!(sig(k.f * (1.0 + m.g)));
        stage["vos"] = json!(sig(off / (1.0 + m.g)));
        units.push(json!({ "type": "opamp", "variant": "5pin", "p": stage, "pins": [b, a, out, vp, vn] }));
    } else {
        let d = node();
        // the controls of the difference stage: the inputs, or the input op-amps with the gain resistors
        let (mut c, mut g) = ((ip, im), m.g);
        // the gain straight from the inputs, on a part without gain when its resistor pins are open
        let mut direct = None;
        if let (Some((g0, kr)), &[p1, p2]) = (gain_law(m), st.all("rg").as_slice()) {
            let (o1, o2) = (node(), node());
            let gs = stage_gain(m, g0);
            let rf = kr / (2.0 * gs);
            // without an open gain their outputs reach twice the input difference: rails of three times the supply
            let (mut hi, mut lo) = (vp, vn);
            if m.rg0.is_some() {
                (hi, lo) = (node(), node());
                units.push(json!({ "type": "vcvs", "p": { "gain": 1 }, "pins": [hi, vp, vp, vn] }));
                units.push(json!({ "type": "vcvs", "p": { "gain": 1 }, "pins": [lo, vn, vn, vp] }));
            }
            for (inp, p, o) in [(ip, p1, o1), (im, p2, o2)] {
                let mut q = json!({ "gain": 1e6, "gbw": sig(k.f_in.unwrap_or(1e9)), "slew": sig(k.slew * 100.0), "iq": 0, "rout": 1.0 });
                if let Some(f) = k.f2 {
                    q["fp2"] = json!(sig(f));
                }
                units.push(json!({ "type": "opamp", "variant": "5pin", "p": q, "pins": [inp, p, o, hi, lo] }));
                units.push(json!({ "type": "res", "p": { "r": sig6(rf) }, "pins": [p, o] }));
                if let Some(f) = k.fz {
                    units.push(json!({ "type": "cap", "p": { "c": sig6(1.0 / (std::f64::consts::TAU * rf * f)) }, "pins": [p, o] }));
                }
            }
            (c, g) = ((o1, o2), gs);
            direct = m.rg0.map(|_| g0 - gs);
        }
        stage["gbw"] = json!(sig(k.f));
        if one_ref && direct.is_none() && m.cm.abs() < 1e-5 * m.g {
            stage["vos"] = json!(sig(off));
            units.push(json!({ "type": "vcvs", "p": { "gain": sig6(g) }, "pins": [d, refs[0], c.0, c.1] }));
        } else {
            // offset, inputs, common mode, references and supplies in one sum
            let mut ctl: Vec<(usize, usize, f64)> = vec![(c.0, c.1, g)];
            ctl.extend(direct.map(|x| (ip, im, x)));
            let mut p0 = off;
            for (i, &r) in refs.iter().enumerate() {
                ctl.push((r, GND, m.refs[i]));
            }
            for (pin, x) in [(vp, m.kp), (vn, m.kn)] {
                if x.abs() > 2e-3 {
                    ctl.push((pin, GND, x));
                }
            }
            // half of it from each input: both gains are the part's own (SSM-2017P: 1.02 and -0.96)
            let halves: &[usize] = if ctl.len() < 3 { &[ip, im] } else { &[ip] };
            if m.cm.abs() >= 1e-5 * m.g && ctl.len() < 4 {
                ctl.extend(halves.iter().map(|&i| (i, GND, m.cm / halves.len() as f64)));
                p0 -= m.cm * mid;
            }
            ctl.truncate(4);
            let mut poly = vec![sig6(p0)];
            poly.extend(ctl.iter().map(|x| sig6(x.2)));
            let mut pins = vec![json!(d), json!("gnd")];
            for (a, b, _) in &ctl {
                pins.push(json!(a));
                pins.push(if *b == GND { json!("gnd") } else { json!(b) });
            }
            let mut u = json!({ "type": "vcvs", "p": { "poly": poly }, "pins": pins });
            if ctl.len() > 1 {
                u["variant"] = json!(format!("poly{}", ctl.len()));
            }
            units.push(u);
        }
        units.push(json!({ "type": "opamp", "variant": "5pin", "p": stage, "pins": [d, sense, out, vp, vn] }));
        // input resistance and bias current
        for (pin, y, i) in [(ip, m.y[0], m.ib[0]), (im, m.y[1], m.ib[1])] {
            if y > 1e-10 {
                units.push(json!({ "type": "res", "p": { "r": sig6(1.0 / y) }, "pins": [pin, "gnd"] }));
            }
            let i = i - y.max(0.0) * mid;
            if i.abs() > 1e-10 {
                units.push(json!({ "type": "idc", "p": { "i": sig(i) }, "pins": ["gnd", pin] }));
            }
        }
    }
    for u in &mut units {
        for p in u["pins"].as_array_mut()? {
            if p.is_string() {
                *p = json!(n + inner);
            }
        }
    }
    Some(json!({ "type": "multi", "nodes": inner, "p": {}, "units": units }))
}

/// Six significant digits: gains and resistors are ratios the limits judge at 1 %.
pub(super) fn sig6(x: f64) -> f64 {
    if !x.is_finite() || x == 0.0 {
        return x;
    }
    format!("{x:.5e}").parse().unwrap_or(x)
}

/// Error of each figure over its limit.
fn norms(st: &Stage, o: &Read, m: &Read) -> BTreeMap<String, f64> {
    let mut e = BTreeMap::new();
    let mut put = |k: &str, x: f64| {
        e.insert(k.to_string(), if x.is_finite() { x } else { 99.0 });
    };
    let vs = st.vp - st.vn;
    let rel = |a: f64, b: f64| (a - b).abs() / b.abs().max(1e-30);
    put("gain", rel(o.gp, m.gp).max(rel(o.gn, m.gn)) / 0.01);
    for (i, r) in m.refs.iter().enumerate() {
        put("reference", (o.refs.get(i).copied().unwrap_or(0.0) - r).abs() / 0.01);
    }
    put("offset", (o.out0 - m.out0).abs() / (0.5e-3 * m.g + 5e-3));
    // a figure the vendor's model gives and the record does not is over its limit
    let mut opt = |k: &str, a: Option<f64>, b: Option<f64>, f: &dyn Fn(f64, f64) -> f64| {
        if let Some(b) = b {
            put(k, a.map_or(99.0, |a| f(a, b)));
        }
    };
    opt("bandwidth", o.f3, m.f3, &|a, b| rel(a, b) / 0.10);
    opt("slew", o.slew, m.slew, &|a, b| rel(a, b) / 0.15);
    opt("high level", o.hi, m.hi, &|a, b| (a - b).abs() / (0.05 * vs));
    opt("low level", o.lo, m.lo, &|a, b| (a - b).abs() / (0.05 * vs));
    opt("supply current", o.iq, m.iq, &|a, b| (a - b).abs() / (0.2 * b).max(1e-6));
    for (i, (g, f)) in m.rg.iter().enumerate() {
        let w = o.rg.get(i).copied();
        put(&format!("gain with {}", fmt_si(RGS[i], "ohm")), w.map_or(99.0, |w| rel(w.0, *g) / 0.02));
        if let Some(f) = f {
            put(&format!("bandwidth with {}", fmt_si(RGS[i], "ohm")), w.and_then(|w| w.1).map_or(99.0, |a| rel(a, *f) / 0.10));
        }
    }
    e
}

type Fit = (f64, BTreeMap<String, f64>, Value);

/// The output pole, the input product and a third pole together, for a part whose bandwidth at a gain in the middle one pole per stage
/// does not give: a second pole of the input op-amps, else the capacitor across the gain resistors. None when neither is better.
fn three_bandwidths(st: &Stage, m: &Read, k: Knobs, best: Option<&Fit>) -> Result<Option<Fit>, NgFail> {
    let first = third_pole(st, m, k.clone(), best, false)?;
    let second = third_pole(st, m, k, first.as_ref().or(best), true)?;
    Ok(second.or(first))
}

/// One of the two of [`three_bandwidths`]; `cap`: the capacitor.
fn third_pole(st: &Stage, m: &Read, mut k: Knobs, best: Option<&Fit>, cap: bool) -> Result<Option<Fit>, NgFail> {
    let Some((score, e, _)) = best else { return Ok(None) };
    if !e.iter().any(|(key, x)| key.starts_with("bandwidth") && *x > 0.5) || m.rg.len() != 2 {
        return Ok(None);
    }
    let all = [Some((m.g, m.f3)), Some(m.rg[0]), Some(m.rg[1])];
    let Some(want) = all.iter().map(|x| x.and_then(|(g, f)| Some((divider(m, g), f?)))).collect::<Option<Vec<(f64, f64)>>>() else { return Ok(None) };
    let mut aim = want.clone();
    for _ in 0..5 {
        let [f, fin, p] = input_loop(&aim, if cap { cap_f3 } else { loop_f3 });
        (k.f, k.f_in, k.f2, k.fz) = (f, Some(fin), Some(p).filter(|_| !cap), Some(p).filter(|_| cap));
        let Some(eq) = record(st, m, &k) else { return Ok(None) };
        let mut dut = Dut::Record(&eq);
        let mut off = 0.0f64;
        for (i, rg) in [None, Some(RGS[0]), Some(RGS[1])].into_iter().enumerate() {
            let Some(b) = bandwidth(&mut dut, st, rg)? else { return Ok(None) };
            aim[i].1 *= (want[i].1 / b).clamp(0.5, 2.0);
            off = off.max((b / want[i].1 - 1.0).abs());
        }
        if off < 0.02 {
            break;
        }
    }
    let Some(eq) = record(st, m, &k) else { return Ok(None) };
    let Some(o) = read(&mut Dut::Record(&eq), st, Some(m))? else { return Ok(None) };
    let e = norms(st, &o, m);
    let s: f64 = e.values().map(|x| x * x).sum();
    Ok((s < *score).then_some((s, e, eq)))
}

fn fit(job: &EquivJob, rig: &mut PinRig, pins: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
    let t0 = Worked::start();
    // LT1101: 100 V/V with both open, 10 V/V with both tied. One fixed gain is no model of it
    let straps = ic::gain_strap_pins(&ic::header_comments_at(&job.path, job.line), pins.len());
    if !straps.is_empty() {
        *why = Some(format!("gainamp-select: pins {} set the gain; no family for a gain set by its pins", straps.iter().map(|&k| pins[k].as_str()).collect::<Vec<_>>().join(", ")));
        return Ok(None);
    }
    let Some(mut st) = find_stage(job, rig, pins, t0)? else {
        *why = Some("gainamp-pins: no pin order gives equal and opposite gains from two inputs; no gain stage".into());
        return Ok(None);
    };
    let Some((g0, ..)) = gains(&mut Dut::Vendor(rig), &st, &st.drive())? else { return Ok(None) };
    if st.all("rg").len() != 2 {
        for r in st.roles.iter_mut().filter(|r| **r == "rg") {
            *r = "x";
        }
        if let Some(s) = find_rg(rig, &st, g0)? {
            st = s;
        }
    }
    let Some(mut m) = read(&mut Dut::Vendor(rig), &st, None)? else {
        *why = Some("gainamp-read: the gain does not repeat".into());
        return Ok(None);
    };
    ic::opamp_debug(&format!("gainamp {}: {:?} on {}/{}: {m:?}", job.mpn, st.roles, st.vp, st.vn));
    let Some(f3) = m.f3 else {
        *why = Some("gainamp-read: no bandwidth below 10 GHz".into());
        return Ok(None);
    };
    if let Some(w) = no_stage(&m, &st) {
        *why = Some(w);
        return Ok(None);
    }
    // its own feedback resistors set the gain of an OPA693, whose last pin is a disable pin that stops ngspice
    if gain_law(&m).is_none() && !own_feedback(m.gp, m.gn) {
        if let Some((i, g)) = gain_pin(rig, &st, m.g)? {
            *why = Some(format!("gainamp-select: pin {} switches the gain, {:.4} V/V to {g:.4} V/V; no family for a programmable gain", pins[i], m.g));
            return Ok(None);
        }
    }
    if is_open_loop(&job.mpn, m.g, f3) {
        *why = Some("gainamp-gain: a gain above 50 with a gain-bandwidth above 500 MHz is an amplifier without feedback; no gain stage".into());
        return Ok(None);
    }
    let short = short_circuit(rig, &st, &m);
    m.isc = short.as_ref().ok().copied().flatten();
    let tau = |a: f64, b: f64| (1.0 / (a * a) - 1.0 / (b * b)).max(1e-30).sqrt().recip();
    let mut k = Knobs {
        f: f3,
        slew: m.slew.unwrap_or(f3 * 6.0 * (st.vp - st.vn)),
        // the input stage's product, from the bandwidth at the highest gain
        f_in: gain_law(&m).map(|_| m.rg.last().and_then(|(g, f)| Some(tau((*f)?, f3) * divider(&m, *g))).unwrap_or(1e9).clamp(1e-3 * f3, 1e12)),
        f2: None,
        fz: None,
        hi: m.hi.map_or(0.0, |v| (st.vp - v).max(0.0)),
        lo: m.lo.map_or(0.0, |v| (v - st.vn).max(0.0)),
    };
    if m.rg0.is_none() && k.f_in.is_some_and(|f| f < 1.05 * f3) {
        // AD8235: 84 kHz of product, 21 kHz at a gain of 5. The input loop rings a little there, the output stage is out
        // of the way
        k.f2 = Some(5.0 * f3);
        k.f = 50.0 * f3;
    }
    let mut best: Option<Fit> = None;
    let mut last = k.clone();
    for _ in 0..8 {
        let Some(eq) = record(&st, &m, &k) else { return Ok(None) };
        let Some(o) = read(&mut Dut::Record(&eq), &st, Some(&m))? else {
            ic::opamp_debug(&format!("gainamp {}: the record does not run: {eq}", job.mpn));
            break;
        };
        let e = norms(&st, &o, &m);
        let score: f64 = e.values().map(|x| x * x).sum();
        ic::opamp_debug(&format!("gainamp {}: {k:?} score {score:.3} {e:?}", job.mpn));
        let better = best.as_ref().map_or(true, |b| score < b.0);
        if better {
            best = Some((score, e.clone(), eq));
            last = k.clone();
        }
        if e.values().all(|x| *x < 0.2) {
            break;
        }
        let step = |x: &mut f64, a: Option<f64>, b: Option<f64>| {
            if let (Some(a), Some(b)) = (a, b) {
                *x *= (b / a).clamp(0.2, 5.0);
            }
        };
        match (&mut k.f2, o.f3, m.f3) {
            // a lower pole rings more: wider
            (Some(p), Some(a), Some(b)) => *p *= (a / b).clamp(0.5, 2.0).powi(3),
            _ => step(&mut k.f, o.f3, m.f3),
        }
        step(&mut k.slew, o.slew, m.slew);
        if let (Some(f), Some(a), Some(b)) = (&mut k.f_in, o.rg.last().and_then(|x| x.1), m.rg.last().and_then(|x| x.1)) {
            *f *= (b / a).clamp(0.2, 5.0);
        }
        if let (Some(a), Some(b)) = (o.hi, m.hi) {
            k.hi = (k.hi + a - b).max(0.0);
        }
        if let (Some(a), Some(b)) = (o.lo, m.lo) {
            k.lo = (k.lo + b - a).max(0.0);
        }
    }
    if let Some(b) = three_bandwidths(&st, &m, last, best.as_ref())? {
        ic::opamp_debug(&format!("gainamp {}: three bandwidths, score {:.3} {:?}", job.mpn, b.0, b.1));
        best = Some(b);
    }
    let Some((_, e, eq)) = best else {
        *why = Some("gainamp-live: the live engine does not run the record".into());
        return Ok(None);
    };
    let (key, worst) = worst_key(&e);
    let mut t = HowText::new("Measured on the vendor model");
    t.figure(format!("gain {:.4} V/V", if own_feedback(m.gp, m.gn) { m.gp } else { m.g }));
    t.figure(format!("bandwidth {}", fmt_si(f3, "Hz")));
    if let Some(s) = m.slew {
        t.figure(format!("slew {}", fmt_si(s, "V/s")));
    }
    if let Some((g0, kr)) = gain_law(&m) {
        t.figure(format!("gain resistor constant {}", fmt_si(kr / stage_gain(&m, g0), "ohm")));
    }
    if let Some(i) = m.iq {
        t.figure(format!("supply current {}", fmt_si(i, "A")));
    }
    let mut detail = format!("gain stage on {}/{} V, pins {:?}: {}; worst error {:.0} % of the limit ({key})", st.vp, st.vn, st.roles, e.iter().map(|(k, v)| format!("{k} {:.0} %", v * 100.0)).collect::<Vec<_>>().join(", "), worst * 100.0);
    // the live op-amp has no limit of its own without the figure: the record says so
    let how = t.how() + current_note(m.isc);
    if m.isc.is_none() {
        detail += if short.is_err() { "; output current not measured: ngspice did not finish with the output shorted" } else { "; output current not measured" };
    }
    Ok(Some(EquivOut {
        id: job.id.clone(),
        mpn: job.mpn.clone(),
        kind: job.kind.clone(),
        status: "fit".into(),
        family: "gainamp".into(),
        equiv: Some(eq),
        err: sig(worst),
        max: sig(worst),
        limit: 1.0,
        over_limit: worst > 1.0,
        how,
        detail,
        ..Default::default()
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stage(roles: &[&'static str]) -> Stage {
        Stage { roles: roles.to_vec(), vp: 15.0, vn: -15.0, rg0: None }
    }

    fn back(st: &Stage, m: &Read, k: &Knobs) -> Read {
        let eq = record(st, m, k).expect("a record");
        read(&mut Dut::Record(&eq), st, Some(m)).unwrap().unwrap_or_else(|| panic!("the record does not run: {eq}"))
    }

    #[test]
    fn a_gain_resistor_sets_the_gain_and_the_bandwidth() {
        // AD620: G = 1 + 49.4 k / RG, 1 MHz at gain 1
        let st = stage(&["inp", "inn", "rg", "rg", "ref", "out", "vp", "vn"]);
        let k = 49.4e3;
        let m = Read { g: 1.0, gp: 1.0, gn: -1.0, refs: vec![1.0], rg: vec![(1.0 + k / RGS[0], None), (1.0 + k / RGS[1], Some(50e3))], f3: Some(1e6), slew: Some(1.2e6), iq: Some(1e-3), hi: Some(13.8), lo: Some(-13.6), isc: Some(18e-3), ..Default::default() };
        let o = back(&st, &m, &Knobs { f: 1e6, slew: 1.2e6, f_in: Some(2.5e6), f2: None, fz: None, hi: 1.2, lo: 1.4 });
        assert!((o.g - 1.0).abs() < 1e-3 && (o.refs[0] - 1.0).abs() < 1e-3, "{o:?}");
        assert!((o.rg[0].0 / 5.94 - 1.0).abs() < 2e-3 && (o.rg[1].0 / 50.4 - 1.0).abs() < 2e-3, "{o:?}");
        assert!((o.rg[1].1.unwrap() / 50e3 - 1.0).abs() < 0.1, "{o:?}");
        assert!((o.hi.unwrap() - 13.8).abs() < 0.25 && (o.lo.unwrap() + 13.6).abs() < 0.25, "{o:?}");
    }

    #[test]
    fn a_micropower_part_is_wider_at_its_lowest_gain_than_its_product_allows() {
        // AD8235: 84 kHz over the gain, 21 kHz at a gain of 5
        let st = stage(&["inp", "inn", "rg", "rg", "ref", "out", "vp", "vn"]);
        let m = Read { g: 5.0, gp: 5.0, gn: -5.0, refs: vec![1.0], rg: vec![(5.0 + 42e3 * 5.0 / RGS[0], None), (5.0 + 42e3 * 5.0 / RGS[1], Some(390.0))], f3: Some(21e3), iq: Some(30e-6), ..Default::default() };
        let k = |f2| Knobs { f: 1e6, slew: 1e6, f_in: Some(17e3), f2, fz: None, hi: 0.1, lo: 0.1 };
        let (flat, rings) = (back(&st, &m, &k(None)).f3.unwrap(), back(&st, &m, &k(Some(82.6e3))).f3.unwrap());
        assert!((flat / 17e3 - 1.0).abs() < 0.03 && (rings / 21e3 - 1.0).abs() < 0.03, "{flat} {rings}");
    }

    #[test]
    fn an_input_loop_that_rings_at_the_lowest_gain_gives_three_bandwidths() {
        let of = [20e6, 40e6, 3e6];
        let want: Vec<(f64, f64)> = [1.0, 6.0, 51.0].iter().map(|n| (*n, loop_f3(*n, of))).collect();
        assert!(want[0].1 > 2.0 * want[1].1, "{want:?}");
        let got = input_loop(&want, loop_f3);
        for (n, f) in &want {
            assert!((loop_f3(*n, got) / f - 1.0).abs() < 0.01, "{got:?} for {want:?}");
        }
        // the record in the live engine, from a fit that has one pole per stage
        let st = stage(&["inp", "inn", "rg", "rg", "ref", "out", "vp", "vn"]);
        let rg = |r: f64, f: f64| (1.0 + 50e3 / r, Some(f));
        let m = Read { g: 1.0, gp: 1.0, gn: -1.0, refs: vec![1.0], rg: vec![rg(RGS[0], want[1].1), rg(RGS[1], want[2].1)], f3: Some(want[0].1), iq: Some(3e-3), light: 1.0, ..Default::default() };
        let k = Knobs { f: want[0].1, slew: 1e9, f_in: Some(40e6), f2: None, fz: None, hi: 1.0, lo: 1.0 };
        let one = (1e9, BTreeMap::from([("bandwidth with 10 kohm".to_string(), 9.0)]), Value::Null);
        let (_, e, _) = three_bandwidths(&st, &m, k, Some(&one)).unwrap().unwrap();
        assert!(e.iter().filter(|(k, _)| k.starts_with("bandwidth")).all(|(_, x)| *x < 0.3), "{e:?}");
    }

    #[test]
    fn a_capacitor_across_the_gain_resistors_gives_three_bandwidths() {
        // LT1167: 7.5 MHz at a gain of 1, 1.23 MHz at 5.9 and 218 kHz at 50; no second pole of the input op-amps gives them
        let st = stage(&["rg", "inn", "inp", "vn", "ref", "out", "vp", "rg"]);
        let rg = |r: f64, f: f64| (1.0 + 49.4e3 / r, Some(f));
        let m = Read { g: 1.0, gp: 1.0, gn: -1.0, refs: vec![1.0], rg: vec![rg(RGS[0], 1.226e6), rg(RGS[1], 217.7e3)], f3: Some(7.514e6), iq: Some(9e-4), light: 1.0, ..Default::default() };
        let k = Knobs { f: 12.5e6, slew: 4.5e8, f_in: Some(11e6), f2: None, fz: None, hi: 0.9, lo: 0.6 };
        let one = (1e9, BTreeMap::from([("bandwidth with 10 kohm".to_string(), 4.76)]), Value::Null);
        let (_, e, eq) = three_bandwidths(&st, &m, k, Some(&one)).unwrap().unwrap();
        assert!(e.iter().filter(|(k, _)| k.starts_with("bandwidth")).all(|(_, x)| *x < 0.3), "{e:?}");
        assert!(eq["units"].as_array().unwrap().iter().any(|u| u["type"] == "cap"), "{eq}");
    }

    #[test]
    fn a_difference_amplifier_keeps_its_input_resistors() {
        // INA105: four 25 kohm resistors, the sense pin on the output
        let st = stage(&["ref", "inn", "inp", "vn", "sense", "out", "vp"]);
        let m = Read { g: 1.0, gp: 1.0, gn: -1.0, refs: vec![1.0], y: [1.0 / 50e3, 1.0 / 25e3, -0.5 / 25e3], f3: Some(1e6), slew: Some(3e6), iq: Some(1.5e-3), ..Default::default() };
        let k = Knobs { f: 1e6, slew: 3e6, f_in: None, f2: None, fz: None, hi: 1.5, lo: 1.5 };
        assert!(record(&st, &m, &k).unwrap()["units"][0]["type"] == "res");
        let o = back(&st, &m, &k);
        assert!((o.g - 1.0).abs() < 1e-3 && (o.y[0] * 50e3 - 1.0).abs() < 0.01 && (o.y[1] * 25e3 - 1.0).abs() < 0.01, "{o:?}");
        assert!((o.f3.unwrap() / 1e6 - 1.0).abs() < 0.05, "{o:?}");
    }

    #[test]
    fn two_references_share_the_output_level() {
        // INA240: gain 20, output at the mean of REF1 and REF2
        let st = stage(&["inp", "inn", "out", "vp", "vn", "ref", "ref"]);
        let m = Read { g: 20.0, gp: 20.0, gn: -20.0, refs: vec![0.5, 0.5], out0: 0.02, f3: Some(400e3), slew: Some(2e6), iq: Some(1.8e-3), ..Default::default() };
        let o = back(&st, &m, &Knobs { f: 400e3, slew: 2e6, f_in: None, f2: None, fz: None, hi: 0.1, lo: 0.1 });
        assert!((o.g / 20.0 - 1.0).abs() < 1e-3 && (o.refs[0] - 0.5).abs() < 1e-3 && (o.refs[1] - 0.5).abs() < 1e-3, "{o:?}");
        assert!((o.out0 - 0.02).abs() < 1e-3, "{o:?}");
    }

    #[test]
    fn a_sweep_that_ends_at_the_rail_is_no_gain() {
        // 25 V/V on 5/-5 V: 0.2 V at the input is just past the output's end
        let st = Stage { vp: 5.0, vn: -5.0, ..stage(&["inp", "inn", "rg", "rg", "ref", "out", "vp", "vn"]) };
        let m = Read { g: 25.0, gp: 25.0, gn: -25.0, refs: vec![1.0], f3: Some(1e5), slew: Some(1e6), iq: Some(1e-3), ..Default::default() };
        let eq = record(&st, &m, &Knobs { f: 1e5, slew: 1e6, f_in: None, f2: None, fz: None, hi: 0.27, lo: 0.27 }).unwrap();
        let (gp, _, _, dv) = gains(&mut Dut::Record(&eq), &st, &st.drive()).unwrap().unwrap();
        assert!((gp - 25.0).abs() < 0.05 && dv == 0.02, "{gp} {dv}");
    }

    #[test]
    fn a_known_gain_is_not_read_past_the_supply() {
        // 51 V/V on 5/-5 V: 0.2 V at the input is 10 V at the output
        let st = Stage { vp: 5.0, vn: -5.0, ..stage(&["inp", "inn", "rg", "rg", "ref", "out", "vp", "vn"]) };
        let m = Read { g: 51.0, gp: 51.0, gn: -51.0, refs: vec![1.0], f3: Some(1e5), slew: Some(1e6), iq: Some(1e-3), ..Default::default() };
        let eq = record(&st, &m, &Knobs { f: 1e5, slew: 1e6, f_in: None, f2: None, fz: None, hi: 0.1, lo: 0.1 }).unwrap();
        let (gp, _, _, dv) = gains_at(&mut Dut::Record(&eq), &st, &st.drive(), 51.0).unwrap().unwrap();
        assert!((gp - 51.0).abs() < 0.1 && dv == 0.02, "{gp} {dv}");
        assert!(gains_at(&mut Dut::Record(&eq), &st, &st.drive(), 1e6).unwrap().is_none());
    }

    #[test]
    fn a_stage_without_a_measured_output_current_has_no_limit_and_says_so() {
        // the record carries no value of its own in place of the figure
        let st = stage(&["inp", "inn", "vp", "vn", "out", "ref"]);
        let m = Read { g: 20.0, gp: 20.0, gn: -20.0, refs: vec![1.0], f3: Some(5e4), slew: Some(1e6), iq: Some(1e-4), hi: Some(14.0), lo: Some(-14.0), ..Default::default() };
        let k = Knobs { f: 5e4, slew: 1e6, f_in: None, f2: None, fz: None, hi: 1.0, lo: 1.0 };
        assert!(!record(&st, &m, &k).unwrap().to_string().contains("isc"));
        assert!(record(&st, &Read { isc: Some(0.02), ..m }, &k).unwrap().to_string().contains("\"isc\":0.02"));
        assert!(current_note(None).contains("not measured") && current_note(Some(0.02)).is_empty());
    }

    #[test]
    fn unequal_gains_from_the_inputs_are_both_kept() {
        // SSM-2017P
        let st = stage(&["inp", "inn", "vp", "vn", "out", "ref", "rg", "rg"]);
        let m = Read { g: 0.989, gp: 1.023, gn: -0.955, cm: 0.068, refs: vec![1.0], rg: vec![(2.0, None), (11.2, Some(1e6))], f3: Some(3.7e6), slew: Some(1.7e7), iq: Some(1.26e-2), ..Default::default() };
        let o = back(&st, &m, &Knobs { f: 3.7e6, slew: 1.7e7, f_in: Some(1.2e7), f2: None, fz: None, hi: 1.0, lo: 1.0 });
        assert!((o.gp - 1.023).abs() < 2e-3 && (o.gn + 0.955).abs() < 2e-3, "{o:?}");
    }

    #[test]
    fn a_part_with_its_own_feedback_resistors_has_two_gains() {
        // THS4302: gain 5 from IN+, -4 from IN- through 50 ohm
        let st = stage(&["inp", "inn", "vp", "vn", "out", "en"]);
        let m = Read { g: 4.5, gp: 5.0, gn: -4.0, cm: 1.0, y: [0.0, 1.0 / 50.0, -1.0 / 50.0], f3: Some(2e9), slew: Some(5e9), iq: Some(37e-3), ..Default::default() };
        let o = back(&st, &m, &Knobs { f: 2e9, slew: 5e9, f_in: None, f2: None, fz: None, hi: 1.0, lo: 1.0 });
        assert!((o.gp - 5.0).abs() < 0.01 && (o.gn + 4.0).abs() < 0.01 && (o.y[1] * 50.0 - 1.0).abs() < 0.01, "{o:?}");
    }

    #[test]
    fn a_part_without_gain_when_its_resistor_pins_are_open() {
        // AMP04: G = 100 k / RG, read with 100 kohm
        let st = Stage { roles: vec!["rg", "inn", "inp", "vn", "ref", "out", "vp", "rg"], vp: 5.0, vn: -5.0, rg0: Some(RG0) };
        let k = 100e3;
        let m = Read { g: 1.0, gp: 1.0, gn: -1.0, refs: vec![1.0], rg: vec![(k / RGS[0], None), (k / RGS[1], Some(30e3))], rg0: Some(RG0), f3: Some(300e3), slew: Some(0.5e6), iq: Some(0.7e-3), hi: Some(4.0), lo: Some(-4.0), ..Default::default() };
        let (g0, kr) = gain_law(&m).unwrap();
        assert!(g0.abs() < 1e-9 && (kr - k).abs() < 1e-3, "{g0} {kr}");
        assert!((divider(&m, 100.0) - 101.0).abs() < 1e-6);
        let knobs = Knobs { f: 300e3, slew: 0.5e6, f_in: Some(3e6), f2: None, fz: None, hi: 1.0, lo: 1.0 };
        let o = back(&st, &m, &knobs);
        for (g, want) in [(o.g, 1.0), (o.rg[0].0, 10.0), (o.rg[1].0, 100.0), (o.refs[0], 1.0)] {
            assert!((g / want - 1.0).abs() < 2e-3, "{g} for {want}: {o:?}");
        }
        // the swing of the AMP04 on 5/-5 V: the input stage must not limit it
        assert!((o.hi.unwrap() - 4.0).abs() < 0.1 && (o.lo.unwrap() + 4.0).abs() < 0.1, "{o:?}");
        // the knobs of the AMP04 itself: its record had no operating point
        let o = back(&st, &m, &Knobs { f: 27e6, slew: 53759.0, f_in: Some(383866.0), f2: Some(2.7e6), fz: None, hi: 1.01, lo: 0.0133 });
        assert!((o.slew.unwrap() / 54e3 - 1.0).abs() < 0.02 && (o.rg[0].0 - 10.0).abs() < 0.01, "{o:?}");
        // the pins open: no gain
        let open = Stage { rg0: None, ..st.clone() };
        let eq = record(&st, &m, &knobs).unwrap();
        assert!(gains(&mut Dut::Record(&eq), &open, &open.drive()).unwrap().is_none());
    }

    #[test]
    fn a_gain_of_one_swings_with_the_inputs_inside_their_range() {
        bs_ngspice::require_ngspice!();
        // INA188 on 5/-5 V: an input above 3.5 V turns its stage over
        let text = "* INA\n.subckt INA IN+ IN- V+ V- OUT REF\nB1 a 0 V=V(IN+)<V(V+)-1.5 ? V(IN+) : V(V-)\nB2 b 0 V=V(IN-)<V(V+)-1.5 ? V(IN-) : V(V-)\nB3 c 0 V=min(max(V(a)-V(b)+V(REF),V(V-)+0.1),V(V+)-0.1)\nR1 c d 1k\nC1 d 0 160p\nE1 e 0 d 0 1\nR2 e OUT 10\nR3 V+ V- 10k\n.ends\n";
        let d = super::super::network::tests::deck(text);
        let mut rig = PinRig { deck: &d, mode: crate::ng::Mode::Ltpsa, model: "INA".into(), nodes: vec!["0".into(); 6], timeout: Duration::from_secs(20), dead: false, params: vec![], gentle: false };
        let st = Stage { roles: vec!["inp", "inn", "vp", "vn", "out", "ref"], vp: 5.0, vn: -5.0, rg0: None };
        let m = read(&mut Dut::Vendor(&mut rig), &st, None).unwrap_or_else(|e| panic!("{}", e.message)).unwrap();
        assert!((m.hi.unwrap() - 4.9).abs() < 0.05 && (m.lo.unwrap() + 4.9).abs() < 0.05 && m.near, "{m:?}");
        assert!(no_stage(&m, &st).is_none());
    }

    #[test]
    fn a_transconductance_amplifier_is_no_gain_stage() {
        let m = Read { light: 1.0, hi: Some(4.0), lo: Some(-4.0), ..Default::default() };
        let st = Stage { roles: vec![], vp: 5.0, vn: -5.0, rg0: None };
        assert!(no_stage(&m, &st).is_none());
        let stuck = Read { kn: 1.0024, out0: -3.9, ..m.clone() };
        assert!(no_stage(&stuck, &st).unwrap().contains("gainamp-rail") && no_stage(&Read { out0: -4.99, ..stuck }, &st).is_none());
        assert!(no_stage(&Read { light: 9.3, ..m.clone() }, &st).unwrap().contains("gainamp-load"));
        assert!(no_stage(&Read { hi: Some(-3.715), lo: Some(-3.752), ..m }, &st).unwrap().contains("37 mV"));
    }

    #[test]
    fn an_op_amp_is_no_gain_stage() {
        assert!(is_open_loop("THS6222", 495.0, 12.2e6) && !is_open_loop("X", 1000.0, 4e3) && !is_open_loop("X", 10.0, 1e9));
        assert!(!is_open_loop("INA848", 2000.0, 2.8e6));
        assert!(is_stage(10.0, -9.9));
        assert!(!is_stage(1e5, -1e5));
        assert!(!is_stage(1.0, 0.0));
        assert!(!is_stage(1.0, -0.5));
    }

    #[test]
    fn pin_names_give_the_gain_and_reference_pins() {
        assert_eq!(named_role("RG+"), Some("rg"));
        assert_eq!(named_role("Vref2"), Some("ref"));
        assert_eq!(named_role("SENSE"), Some("sense"));
        assert_eq!(named_role("46"), None);
    }
}
