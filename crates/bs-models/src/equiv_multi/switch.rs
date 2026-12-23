//! Voltage switches: load switches, protected switches (e-fuses) and power muxes (`bspice models equiv --family
//! multi`, `models generic`).
//!
//! A part is a switch when its pins name a supply input (VIN / IN; a high-side switch may supply through VS), an output
//! (VOUT / OUT), a ground and an enable input (ON / EN / EN_UVLO / STB; active-low ON_N / EN_N / ENb / SHDN, or the
//! single-channel EN1). The vendor model is measured in ngspice and mapped onto the engine's `loadsw` block (variant
//! `loadsw`: VIN, VOUT, ON, GND; variant `efuse`: VIN, VOUT, EN, ILIM, GND when the part's ILIM pin sets its limit as
//! `k_ilim / R_ILIM`, tested by measuring the short-circuit current with the ILIM resistor and with half of it):
//!
//! | figure | how it is measured | limit |
//! |---|---|---|
//! | enable polarity | the EN level that turns the output on at a 10-100 mA load (the pin name is not trusted: an `ON` pin can be active low) | - |
//! | on-resistance | (V(VIN) - V(VOUT)) / (V(VOUT) / R_L) at a 100 mA load, at two supply voltages (10 mA for a part whose current limit is below 100 mA) | 10 % |
//! | turn-on and turn-off enable threshold | the largest V(EN) that still turns the output on (turn-on) and the largest V(EN) that keeps it on (turn-off), each by bisection over EN steps of a transient: EN is driven off first, then to the candidate, and V(VOUT) is read after it settles | 2 % |
//! | enable hysteresis | turn-on threshold minus turn-off threshold | 20 % |
//! | rise time | V(VOUT) 10 % to 90 % after an EN step, with no external slew capacitor | 25 % |
//! | current limit | the current into a load swept from 0.9 VIN to 0 through a series resistor, with 100 kOhm on an ILIM pin (half of it once more: the 1 / R test); a current below the resistance-limited value is the limit: `k_ilim / R_ILIM` on an ILIM pin whose limit follows 1 / R, else a fixed internal `ilim` at the bench resistor | 15 % |
//!
//! The enable thresholds are measured with transients because many vendor models are stateful (an internal turn-on
//! latch): their DC operating point can be a different solution than the one EN high reaches, and a DC sweep or an
//! operating point alone reports a part that never turns on, or an off-state that depends on the previous bench. The EN
//! steps are the same shape the live block sees, and the bisection resolves the threshold to a few millivolts.
//!
//! The fit is the geometric mean of the two supply points for the on-resistance, the turn-on threshold and the current
//! limit and the mean for the hysteresis; the error is the worst of the fitted block against the vendor model on the
//! same benches, each figure divided by its own limit (`err` = worst ratio, `limit = 1.0`, `over_limit` when it passes
//! 1.0). The on resistance, the thresholds and the current limit are checked at both supplies, so a part whose Ron,
//! threshold or limit moves with VIN is reported over its limit rather than fitted at one point. The rise time is
//! fitted on the engine's own 10-90 % rise (the engine's `t_rise` is the full ramp; the smoothstep's 10-90 % is 0.61
//! of it, the e-fuse's linear ramp 0.8).
//!
//! A half-bridge power stage has no VOUT / EN: its pass path is VIN -> VSWH (the switch node) driven by the high-side
//! gate GATEH, with GATEL driving the low-side switch to ground. The template fits that high-side switch with the gate
//! as its control input: the on bench drives the gate 10 V above VIN (the usual high-side drive), the on-resistance and
//! the rise time are measured there (a 1 us gate edge, so the output rise is resolved by a 20 ns bench step), and the
//! threshold is the gate voltage above VIN at which the output is within 1 % of VIN, from a DC sweep of the gate
//! interpolated at the crossing. The engine maps it onto `loadsw` with `von_ref` = 1 (the ON comparator against VIN
//! instead of GND; the gate stands `von` above the rail). The low-side switch (GATEL) is not part of the block; its
//! on-resistance is measured on the same bench and named in the record.
//!
//! What is not in the switch block and therefore not modelled: a quick-output-discharge pin (the bench leaves it open
//! and the live block runs with `qod = 0`), an external rise-time capacitor on a CT / dVdT pin (the bench leaves it
//! open), a fault flag, current monitoring and the e-fuse fault timer (the live `efuse` block trips after its `t_flt`
//! in limit). A power mux with a second supply input (VIN2) is fitted on its first input only; a part with more than one
//! switch channel is left to the caller with a reason.

use crate::fit_error::FitError;
use super::*;
use crate::bench::{Ana, Bench, El, Src};
use crate::ng::Plot;
use std::collections::BTreeMap;

/// Limits of the switch template: on-resistance 10 %, thresholds 2 %, hysteresis 20 %. The rise time and the current
/// limit take the limits of the same figures elsewhere in the program: the 25 % comparator delay limit and the 15 %
/// regulator current-limit limit.
pub const LIM_RON: f64 = 0.10;
pub const LIM_VTH: f64 = 0.02;
pub const LIM_HYS: f64 = 0.20;
pub const LIM_RISE: f64 = 0.25;
pub const LIM_ILIM: f64 = 0.15;

/// Supply voltages tried in order for the on bench (the first two working ones that are 1.25x to 1.75x apart are the
/// fit and holdout points).
const SUPPLIES: [f64; 14] = [5.0, 3.3, 12.0, 24.0, 8.0, 15.0, 18.0, 36.0, 48.0, 2.5, 1.8, 1.5, 1.2, 0.9];
/// The load currents tried first and, when no supply turns the output on at the first, second: R_L = VIN / I.
const LOAD_CURRENTS: [f64; 2] = [0.1, 0.01];
/// Current-limit bench: the series resistor is at least this and VIN / I_LIM_RANGE; the resistor on an ILIM pin
/// (100 kOhm: V(ILIM) = 1 V for the 10 uA current-source pins, and 0.99 V for a 1 V / 1 kOhm pin), and half that for
/// the check whether the model's limit is proportional to 1 / R (the e-fuse block's ILIM law) or not.
const R_SERIES_MAX: f64 = 0.5;
const R_ILIM: f64 = 100e3;
const R_ILIM_HALF: f64 = 50e3;
/// The current limit is measured up to about this current.
const I_LIM_RANGE: f64 = 10.0;
/// A short-circuit current below this share of the resistance-limited current counts as a current limit.
const LIMIT_SHARE: f64 = 0.75;
/// Enable bisection: iterations and the first probe voltage (the threshold of these parts is 0.4 V to 2 V).
const BISECT: u32 = 11;
const BISECT_FIRST: f64 = 1.5;
/// Gate-input switch (a half-bridge power stage): the gate is driven this many volts above VIN on the on bench (the
/// usual high-side gate drive); its threshold is the gate voltage above VIN where the output reaches this share of
/// VIN (fully enhanced); the gate is swept in 10 mV steps from 0 to VIN + GATE_SWEEP_OVER.
const GATE_DRIVE: f64 = 10.0;
const GATE_ON_SHARE: f64 = 0.99;
const GATE_SWEEP_OVER: f64 = 5.0;
const GATE_SWEEP_STEP: f64 = 0.01;
/// The gate-input on bench: a 1 us gate edge (the edge the template's other steps use) and a 10 ns step, so the
/// output rise of a few hundred nanoseconds is resolved; the gate steps at 0.2 ms and the transient runs 0.5 ms.
const GATE_ON_STOP: f64 = 5e-4;
const GATE_ON_STEP: f64 = 1e-8;
/// t_rise assumed for a gate-input power stage whose vendor model cannot run a transient (its body diode stops the
/// first step): the typical fitted rise of the other half-bridge power stages; the record names it.
const GATE_T_RISE_DEFAULT: f64 = 4e-7;
/// Low-side on-resistance bench (GATEL driven, GATEH at 0): load current from VIN into the switch node.
const GATE_LS_LOAD: f64 = 1.0;
/// The step benches: EN is at the off level for 0.2 ms, then at the candidate; on the turn-off bench it is at the on
/// level until `STEP_OFF_T_ON`, then at the candidate. The EN edges are 1 us (a 1 ns edge is what makes ngspice's
/// PSpice-behavioural models fail their timestep).
const STEP_ON_STOP: f64 = 2.8e-3;
const STEP_OFF_T_ON: f64 = 2.6e-3;
const STEP_OFF_STOP: f64 = 3.8e-3;
const EN_EDGE: f64 = 1e-6;

// ------------------------------------------------------------------------------------------------------ pin roles

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Vin,
    Vout,
    Gnd,
    En,
    Il,
    /// a device supply pin tied to the switch input (VS)
    Vs,
    /// a bias supply pin tied to 5 V (VBIAS, VDD, VCC)
    Bias,
    /// an unused input of a power mux, tied to ground
    Zero,
    Float,
}

/// The pin name without a trailing `_<digits>` duplicate index (VIN_0, VOUT_1).
fn base_name(name: &str) -> String {
    let u = name.trim().to_ascii_uppercase();
    if let Some((b, t)) = u.rsplit_once('_') {
        if !t.is_empty() && t.chars().all(|c| c.is_ascii_digit()) {
            return b.to_string();
        }
    }
    u
}

/// `EN1` -> 1, `OUT2` -> 2; `None` when the number is missing or the name has another suffix.
fn numbered(base: &str, prefix: &str) -> Option<u32> {
    let r = base.strip_prefix(prefix)?;
    if r.is_empty() || !r.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    r.parse().ok()
}

/// Enable roles of a pin: (channel number, active low, priority). Priority orders the plain enables before channel
/// enables and before a standby pin; a smaller number wins.
fn enable_of(base: &str) -> Option<(u32, bool, u8)> {
    let (b, mut low) = if let Some(x) = base.strip_suffix("_N") {
        (x.to_string(), true)
    } else if base == "SHDN" {
        ("EN".to_string(), true)
    } else {
        (base.to_string(), false)
    };
    let b = if !low && b.len() > 2 && b.ends_with('B') && matches!(&b[..b.len() - 1], "EN" | "ON") {
        low = true;
        b[..b.len() - 1].to_string()
    } else {
        b
    };
    match b.as_str() {
        "ON" => Some((0, low, 0)),
        "EN" | "ENABLE" => Some((0, low, 1)),
        "EN_UVLO" | "ENUVLO" | "UVLO" | "EN/UVLO" | "VEN/UVLO" | "VEN" | "SWEN" => Some((0, low, 2)),
        "CE" => Some((0, low, 3)),
        "STB" => Some((0, low, 4)),
        _ => {
            if let Some(n) = numbered(&b, "EN").or_else(|| numbered(&b, "ON")) {
                if n >= 1 {
                    return Some((n, low, 5 + n as u8));
                }
            }
            None
        }
    }
}

fn is_ilim(base: &str) -> bool {
    matches!(base, "ILIM" | "ILM" | "IL" | "IMAX" | "CL" | "PLIM")
}

/// A wired plan: how each subckt pin is used, the engine pin map and the block variant.
#[derive(Clone, Debug)]
struct Plan {
    roles: Vec<Role>,
    map: Vec<usize>,
    variant: &'static str,
    en: usize,
    ilim: Option<usize>,
    vin: usize,
    vout: usize,
    gnd: usize,
    /// a gate-input switch (half-bridge power stage): the control pin is a gate that turns the pass switch on when it
    /// stands `von` above VIN, and the threshold is measured above VIN on a DC sweep
    gate: bool,
    /// the low-side gate pin of a gate-input switch (tied to ground in the benches; not in the block)
    gatel: Option<usize>,
}

impl Plan {
    fn nodes(&self) -> Vec<String> {
        self.roles
            .iter()
            .enumerate()
            .map(|(i, r)| match r {
                Role::Vin | Role::Vs => "vin".into(),
                Role::Vout => "vout".into(),
                Role::Gnd | Role::Zero => "0".into(),
                Role::En => "en".into(),
                Role::Il => "ilim".into(),
                Role::Bias => "vbias".into(),
                Role::Float => format!("fx{i}"),
            })
            .collect()
    }
}

/// The wired plan of a pin list, or the reason the switch template does not take it. Decided from the pin names
/// only: the bench decides whether the part turns on and whether RON/threshold/limit can be measured.
fn plan_of(pins: &[String]) -> Result<Plan, FitError> {
    let n = pins.len();
    let mut prim_in: Vec<usize> = vec![];
    let mut num_in: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    let mut prim_out: Vec<usize> = vec![];
    let mut num_out: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    let mut en_plain: Vec<(usize, bool, u8)> = vec![];
    let mut en_num: BTreeMap<u32, (usize, bool)> = BTreeMap::new();
    let mut ilims: Vec<usize> = vec![];
    let mut gnds: Vec<usize> = vec![];
    let mut vss: Vec<usize> = vec![];
    let mut biases: Vec<usize> = vec![];
    let mut phase: Vec<usize> = vec![];
    let mut gateh: Vec<usize> = vec![];
    let mut gatel: Vec<usize> = vec![];
    let mut vswn: Vec<usize> = vec![];
    for (i, p) in pins.iter().enumerate() {
        let b = base_name(p);
        if matches!(b.as_str(), "GND" | "VSS" | "PAD" | "POWERPAD" | "EP") {
            gnds.push(i);
        } else if b == "VIN" || b == "IN" {
            prim_in.push(i);
        } else if let Some(k) = numbered(&b, "VIN").or_else(|| numbered(&b, "IN")) {
            num_in.entry(k).or_default().push(i);
        } else if b == "VOUT" || b == "OUT" {
            prim_out.push(i);
        } else if let Some(k) = numbered(&b, "VOUT").or_else(|| numbered(&b, "OUT")) {
            num_out.entry(k).or_default().push(i);
        } else if let Some((ch, low, pri)) = enable_of(&b) {
            if ch == 0 {
                en_plain.push((i, low, pri));
            } else {
                en_num.entry(ch).or_insert((i, low));
            }
        } else if matches!(b.as_str(), "GATEH" | "GATE_H" | "GH" | "HG") {
            gateh.push(i);
        } else if matches!(b.as_str(), "GATEL" | "GATE_L" | "GL" | "LG") {
            gatel.push(i);
        } else if matches!(b.as_str(), "PHASE") {
            phase.push(i);
        } else if matches!(b.as_str(), "VSWH" | "VSW") {
            vswn.push(i);
        } else if is_ilim(&b) {
            ilims.push(i);
        } else if b == "VS" || numbered(&b, "VS").is_some() {
            vss.push(i);
        } else if matches!(b.as_str(), "VBIAS" | "VDD" | "VCC") {
            biases.push(i);
        }
    }
    let n_out = if !prim_out.is_empty() { 1 + num_out.len() } else { num_out.len() };
    let n_en = if !en_plain.is_empty() { 1 + en_num.len() } else { en_num.len() };
    let n_ch = n_out.max(n_en).max(1);
    // A single enable driving several output groups that are package duplicates (several OUT pins of one channel, e.g.
    // IN0..IN3 and OUT0..OUT7 of one e-fuse) is one switch; anything else with more than one output is a multi-channel
    // part.
    let duplicate_package = en_plain.len() == 1
        && en_num.is_empty()
        && prim_in.is_empty()
        && prim_out.is_empty()
        && num_in.len() > 1
        && num_out.len() > 1
        && num_in.len() != num_out.len();
    if n_ch > 1 && !duplicate_package {
        return Err(format!("multiple switch channels ({n_ch} outputs or enables); the switch template is one channel").into());
    }
    if gnds.is_empty() {
        return Err("no ground pin (GND / VSS)".into());
    }
    // a gate-input switch (a half-bridge power stage): no VOUT / EN names; the pass path is VIN -> VSWH (the switch
    // node) with the high-side gate GATEH as its control, and GATEL drives the low-side switch to ground
    if prim_out.is_empty() && num_out.is_empty() && en_plain.is_empty() && en_num.is_empty() {
        if let (Some(&gh), Some(_)) = (gateh.first(), vswn.first()) {
            let mut in_group: Vec<usize> = vec![];
            if !prim_in.is_empty() {
                in_group = prim_in.clone();
            } else if num_in.len() == 1 {
                in_group = num_in.values().next().cloned().unwrap_or_default();
            } else if !vss.is_empty() {
                in_group = vss.clone();
            }
            if in_group.is_empty() {
                return Err("no supply input pin (VIN / IN / VS): not a pass switch".into());
            }
            let mut out_group = vswn.clone();
            for &i in &phase {
                if !out_group.contains(&i) {
                    out_group.push(i);
                }
            }
            let mut roles = vec![Role::Float; n];
            for &i in &in_group {
                roles[i] = Role::Vin;
            }
            for &i in &out_group {
                roles[i] = Role::Vout;
            }
            for &i in &gnds {
                roles[i] = Role::Gnd;
            }
            roles[gh] = Role::En;
            for &i in &gatel {
                if roles[i] == Role::Float {
                    roles[i] = Role::Zero;
                }
            }
            for &i in &vss {
                if roles[i] == Role::Float {
                    roles[i] = Role::Vs;
                }
            }
            for &i in &biases {
                if roles[i] == Role::Float {
                    roles[i] = Role::Bias;
                }
            }
            let (vin, vout, gnd) = (in_group[0], out_group[0], gnds[0]);
            return Ok(Plan { roles, map: vec![vin, vout, gh, gnd], variant: "loadsw", en: gh, ilim: None, vin, vout, gnd, gate: true, gatel: gatel.first().copied() });
        }
    }
    if prim_out.is_empty() && num_out.is_empty() {
        return Err("no output pin (VOUT / OUT): not a pass switch".into());
    }
    // supply input: VIN / IN; a high-side switch without one may take VS as the pass input
    let mut in_group: Vec<usize> = vec![];
    let mut extra_in: Vec<usize> = vec![];
    if !prim_in.is_empty() {
        in_group = prim_in.clone();
        // a second named input (VIN1 / VIN2): a power mux on its first input only; the other inputs sit at 0 V
        // (they are not modelled)
        for g in num_in.values() {
            extra_in.extend(g.iter().copied());
        }
    } else if !num_in.is_empty() {
        if duplicate_package {
            for g in num_in.values() {
                in_group.extend(g.iter().copied());
            }
        } else if num_in.len() == 1 {
            in_group = num_in.values().next().cloned().unwrap_or_default();
        } else if num_out.len() <= 1 {
            // power mux: the first input (lowest number) supplies the switch; the other inputs are tied to 0 V
            let Some(&first) = num_in.keys().next() else { return Err("no numbered input pin".into()) };
            in_group = num_in[&first].clone();
            for (k, g) in &num_in {
                if *k != first {
                    extra_in.extend(g.iter().copied());
                }
            }
        } else {
            return Err(format!("multiple switch inputs ({} inputs): not a single pass switch", num_in.len()).into());
        }
    } else if !vss.is_empty() {
        in_group = vss.clone();
    }
    if in_group.is_empty() {
        return Err("no supply input pin (VIN / IN / VS): not a pass switch".into());
    }
    // outputs: the primary VOUT/OUT group, else every numbered group of a single channel
    let mut out_group: Vec<usize> = vec![];
    if !prim_out.is_empty() {
        out_group = prim_out.clone();
        if duplicate_package {
            for g in num_out.values() {
                out_group.extend(g.iter().copied());
            }
        } else if !num_out.is_empty() {
            return Err("output pins of two kinds (OUT and OUTn): not a single pass switch".into());
        }
    } else {
        for g in num_out.values() {
            out_group.extend(g.iter().copied());
        }
    }
    // enable: the highest-priority one; a single channel's EN1/ON1 counts as the plain enable
    let mut cands: Vec<(usize, bool, u8)> = en_plain.clone();
    if cands.is_empty() && en_num.len() == 1 {
        cands.extend(en_num.values().map(|&(i, low)| (i, low, 9)));
    }
    let Some(&(en, _, _)) = cands.iter().min_by_key(|(i, _, pri)| (*pri, *i)) else {
        return Err("no enable pin (ON / EN / EN_UVLO / STB): a power mux or a switch without an enable has no threshold to fit".into());
    };
    if ilims.len() > 1 {
        return Err(format!("{} current-limit pins: not a single-channel switch", ilims.len()).into());
    }
    let ilim = ilims.first().copied();
    let mut roles = vec![Role::Float; n];
    for &i in &in_group {
        roles[i] = Role::Vin;
    }
    for &i in &extra_in {
        roles[i] = Role::Zero;
    }
    for &i in &out_group {
        roles[i] = Role::Vout;
    }
    for &i in &gnds {
        roles[i] = Role::Gnd;
    }
    roles[en] = Role::En;
    if let Some(i) = ilim {
        roles[i] = Role::Il;
    }
    for &i in &vss {
        if roles[i] == Role::Float {
            roles[i] = Role::Vs;
        }
    }
    for &i in &biases {
        if roles[i] == Role::Float {
            roles[i] = Role::Bias;
        }
    }
    let (vin, vout, gnd) = (in_group[0], out_group[0], gnds[0]);
    let (variant, map) = if let Some(ilim) = ilim {
        ("efuse", vec![vin, vout, en, ilim, gnd])
    } else {
        ("loadsw", vec![vin, vout, en, gnd])
    };
    Ok(Plan { roles, map, variant, en, ilim, vin, vout, gnd, gate: false, gatel: None })
}

// ------------------------------------------------------------------------------------------------------ benches

fn spice_src(b: &Bench) -> Vec<String> {
    let all = b.spice_lines('X', "DUT");
    let ana = b.ana.card();
    all.into_iter().filter(|l| !l.starts_with(".options") && !l.starts_with("XDUT ") && *l != ana).collect()
}

fn run_vendor(rig: &mut PinRig, b: &Bench) -> Result<Plot, NgFail> {
    let src = spice_src(b);
    let ana = b.ana.card();
    if let Some(El::Dut { nodes }) = b.els.iter().find(|e| matches!(e, El::Dut { .. })) {
        rig.nodes = nodes.clone();
    }
    rig.run(&b.name, &src, &ana)
}

fn fail(msg: &str) -> NgFail {
    NgFail { kind: "run", message: msg.into(), deck_line: None, lines: vec![], fatal: false }
}

/// Run a bench on the fitted engine block.
fn engine_run(b: &Bench, variant: &str, params: &BTreeMap<String, f64>, map: &[usize]) -> Result<Plot, FitError> {
    let json = b.bsc("loadsw", Some(variant), params, map);
    let c = bs_engine::load(&json.to_string()).map_err(|d| format!("{}: {}", b.name, d.first().map(|x| x.message.clone()).unwrap_or_default()))?;
    let o = bs_engine::analysis::SimOptions { reltol: b.reltol, ..Default::default() };
    let err = |d: Vec<bs_engine::Diag>| format!("{}: {}", b.name, d.first().map(|x| x.message.clone()).unwrap_or_default());
    let mut p = Plot::default();
    match &b.ana {
        Ana::Tran { step, stop } | Ana::TranUic { step, stop } => {
            let w = bs_engine::analysis::tran_with(&c, *stop, *step, &o).map_err(err)?;
            p.x = w.t.clone();
            for s in &w.series {
                p.v.insert(s.name.to_ascii_lowercase(), s.values.clone());
            }
        }
        _ => return Err(format!("{}: only transient benches run on the engine", b.name).into()),
    }
    Ok(p)
}

fn val(p: &Plot, name: &str) -> Option<f64> {
    let v = p.get(name)?;
    v.first().copied()
}

fn median(v: &[f64]) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    s[s.len() / 2]
}

/// Median of the last 5 % of the samples.
fn tail(v: &[f64]) -> f64 {
    let n = v.len();
    if n == 0 {
        return 0.0;
    }
    let k = (n / 20).max(1).min(n);
    median(&v[n - k..])
}

fn value_at(xs: &[f64], ys: &[f64], t: f64) -> Option<f64> {
    if xs.len() != ys.len() || xs.is_empty() {
        return None;
    }
    let k = xs.partition_point(|&x| x < t);
    if k == 0 {
        return ys.first().copied();
    }
    if k >= xs.len() {
        return ys.last().copied();
    }
    let (x0, x1) = (xs[k - 1], xs[k]);
    if x1 <= x0 {
        return Some(ys[k]);
    }
    Some(ys[k - 1] + (ys[k] - ys[k - 1]) * (t - x0) / (x1 - x0))
}

/// First crossing of `level` by `ys` over `xs` in the given direction, linearly interpolated.
fn crossing(xs: &[f64], ys: &[f64], level: f64, rising: bool) -> Option<f64> {
    if xs.len() != ys.len() {
        return None;
    }
    for i in 1..xs.len() {
        let (a, b) = (ys[i - 1], ys[i]);
        let hit = if rising { a < level && b >= level } else { a > level && b <= level };
        if hit && (xs[i] - xs[i - 1]).abs() > 1e-15 {
            return Some(xs[i - 1] + (xs[i] - xs[i - 1]) * (level - a) / (b - a));
        }
    }
    None
}

fn common_els(plan: &Plan, nodes: &[String], rl: Option<f64>, ril: Option<f64>) -> Vec<El> {
    let mut v = vec![];
    if plan.roles.iter().any(|r| *r == Role::Bias) {
        v.push(El::V { name: "VBIAS".into(), p: "vbias".into(), n: "0".into(), src: Src::Dc(5.0) });
    }
    if let Some(r) = ril {
        v.push(El::R { name: "RIL".into(), a: "ilim".into(), b: "0".into(), r });
    }
    for (i, n) in nodes.iter().enumerate() {
        if n.starts_with("fx") {
            v.push(El::R { name: format!("RF{i}"), a: n.clone(), b: "0".into(), r: 1e9 });
        }
    }
    if let Some(r) = rl {
        v.push(El::R { name: "RL".into(), a: "vout".into(), b: "0".into(), r });
    }
    v
}

/// Control voltage levels: (on level, off level) in pin volts. A logic enable is driven to the lower of VIN and 5 V
/// for the on level (active low: to ground); a gate input of a half-bridge power stage is driven to VIN + GATE_DRIVE
/// and held at 0 V when off.
fn en_levels(plan: &Plan, en_low: bool, vin: f64) -> (f64, f64) {
    if plan.gate {
        return (vin + GATE_DRIVE, 0.0);
    }
    let hi = vin.min(5.0).max(0.5);
    if en_low {
        (0.0, hi)
    } else {
        (hi, 0.0)
    }
}

/// The EN step bench: EN is at the off level for 0.2 ms, then steps to `cand` and stays there (on bench with `cand`
/// the on level, the step bench with a candidate threshold).
fn step_on_bench(plan: &Plan, nodes: &[String], vin: f64, en_low: bool, rl: f64, cand: f64, stop: f64, edge: f64) -> Bench {
    let (_, off) = en_levels(plan, en_low, vin);
    let mut els = common_els(plan, nodes, Some(rl), plan.ilim.map(|_| R_ILIM));
    els.push(El::V { name: "VIN".into(), p: "vin".into(), n: "0".into(), src: Src::Dc(vin) });
    els.push(El::V { name: "VEN".into(), p: "en".into(), n: "0".into(), src: Src::Pulse { v1: off, v2: cand, td: 0.2e-3, tr: edge, pw: stop, per: 2.0 * stop } });
    els.push(El::Dut { nodes: nodes.to_vec() });
    Bench { name: "switch EN step".into(), els, ana: Ana::Tran { step: stop / 450.0, stop }, reltol: 1e-4 }
}

/// The turn-off step bench: EN is at the off level for 0.1 ms, at the on level until `t_on`, then at `cand`.
/// Two series sources: V(en) = V(ena) - V(ena, en).
fn step_off_bench(plan: &Plan, nodes: &[String], vin: f64, en_low: bool, rl: f64, cand: f64, t_on: f64, stop: f64) -> Bench {
    let (on, off) = en_levels(plan, en_low, vin);
    let mut els = common_els(plan, nodes, Some(rl), plan.ilim.map(|_| R_ILIM));
    els.push(El::V { name: "VIN".into(), p: "vin".into(), n: "0".into(), src: Src::Dc(vin) });
    els.push(El::V { name: "VENA".into(), p: "ena".into(), n: "0".into(), src: Src::Pulse { v1: off, v2: on, td: 0.1e-3, tr: EN_EDGE, pw: stop, per: 2.0 * stop } });
    if (on - cand).abs() > 1e-9 {
        els.push(El::V { name: "VENB".into(), p: "ena".into(), n: "en".into(), src: Src::Pulse { v1: 0.0, v2: on - cand, td: t_on, tr: EN_EDGE, pw: stop, per: 2.0 * stop } });
    }
    els.push(El::Dut { nodes: nodes.to_vec() });
    Bench { name: "switch EN turn-off".into(), els, ana: Ana::Tran { step: stop / 650.0, stop }, reltol: 1e-4 }
}

/// The rise-time / on bench: EN steps to the on level at 0.2 ms; the output settles across the load.
fn on_bench(plan: &Plan, nodes: &[String], vin: f64, en_low: bool, rl: f64, stop: f64) -> Bench {
    let (on, _) = en_levels(plan, en_low, vin);
    if plan.gate {
        // the gate-input on bench: a 1 us gate edge (the template's other steps) and a 20 ns step for the output rise
        let mut b = step_on_bench(plan, nodes, vin, en_low, rl, on, stop, EN_EDGE);
        b.ana = Ana::Tran { step: GATE_ON_STEP, stop };
        return b;
    }
    step_on_bench(plan, nodes, vin, en_low, rl, on, stop, 1e-8)
}

/// The current-limit bench: VOUT feeds a series resistor into a voltage source swept from 0.9 VIN to 0 V after the
/// switch has turned on, so a resistance-limited switch reaches about 10 A at the short and a current-limited one
/// stops at its limit.
fn limit_bench(plan: &Plan, nodes: &[String], vin: f64, en_low: bool, rs: f64, ril: Option<f64>) -> Bench {
    let (on, off) = en_levels(plan, en_low, vin);
    let stop = 5.0e-3;
    let edge = if plan.gate { EN_EDGE } else { 1e-8 };
    let mut els = common_els(plan, nodes, None, ril);
    els.push(El::V { name: "VIN".into(), p: "vin".into(), n: "0".into(), src: Src::Dc(vin) });
    els.push(El::V { name: "VEN".into(), p: "en".into(), n: "0".into(), src: Src::Pulse { v1: off, v2: on, td: 0.2e-3, tr: edge, pw: stop, per: 2.0 * stop } });
    els.push(El::R { name: "RS".into(), a: "vout".into(), b: "vs".into(), r: rs });
    els.push(El::V { name: "VS".into(), p: "vs".into(), n: "0".into(), src: Src::Pulse { v1: 0.9 * vin, v2: 0.0, td: 2.5e-3, tr: 2.0e-3, pw: stop, per: 2.0 * stop } });
    els.push(El::Dut { nodes: nodes.to_vec() });
    Bench { name: "switch current limit".into(), els, ana: Ana::Tran { step: 5e-6, stop }, reltol: 1e-4 }
}

// ------------------------------------------------------------------------------------------------------ measures

/// (on-resistance, on output voltage, 10-90 % rise time, stop used) from the on bench.
struct OnMeas {
    ron: f64,
    vout: f64,
    rise: f64,
    rise_stop: f64,
}

fn measure_on(rig: &mut PinRig, plan: &Plan, nodes: &[String], vin: f64, en_low: bool, iload: f64) -> Result<Option<OnMeas>, NgFail> {
    let rl = vin / iload;
    let reltol = if iload < 0.05 { 1e-6 } else { 1e-4 };
    let mut stop = if plan.gate { GATE_ON_STOP } else { 5e-3 };
    let tries = if plan.gate { 1 } else { 3 };
    for _ in 0..tries {
        let mut b = on_bench(plan, nodes, vin, en_low, rl, stop);
        b.reltol = reltol;
        let p = run_vendor(rig, &b)?;
        let y = p.get("v(vout)").cloned().unwrap_or_default();
        if y.len() < 8 {
            return Ok(None);
        }
        let v = tail(&y);
        let midv = value_at(&p.x, &y, 0.7 * stop).unwrap_or(0.0);
        let settled = (v - midv).abs() < 0.02 * v.max(1e-9);
        if v > 0.7 * vin && settled {
            let t10 = crossing(&p.x, &y, 0.1 * v, true);
            let t90 = crossing(&p.x, &y, 0.9 * v, true);
            let rise = match (t10, t90) {
                (Some(a), Some(b)) if b > a => b - a,
                _ => 0.0,
            };
            let i = v / rl;
            if i <= 1e-7 || vin - v <= 0.0 {
                return Ok(None);
            }
            return Ok(Some(OnMeas { ron: (vin - v) / i, vout: v, rise, rise_stop: stop }));
        }
        // an output still rising: a longer window
        stop *= 6.0;
    }
    Ok(None)
}

/// Turn-on or turn-off enable threshold (pin volts) by bisection over EN steps. `turn_on` is true for the threshold
/// where the output turns on (EN was off, then steps to the candidate); false for the threshold that keeps it on (EN
/// was driven on, then steps to the candidate).
fn bisect_en<F: FnMut(&Bench) -> Result<Plot, NgFail>>(plan: &Plan, nodes: &[String], vin: f64, en_low: bool, rl: f64, turn_on: bool, mut run: F) -> Result<Option<f64>, NgFail> {
    let (on, off) = en_levels(plan, en_low, vin);
    let hi = on.max(off).max(1.0);
    // known on at the on level, known off at the off level; bisect the interval between them
    let (mut on_side, mut off_side) = (on, off);
    let first = if hi > BISECT_FIRST { BISECT_FIRST } else { 0.75 * hi };
    for k in 0..BISECT {
        let c = if k == 0 {
            first
        } else {
            // geometric mean keeps the steps small near the low end of an enable threshold
            if on_side > 0.0 && off_side > 0.0 {
                (on_side * off_side).sqrt()
            } else {
                0.5 * (on_side + off_side)
            }
        };
        let b = if turn_on {
            step_on_bench(plan, nodes, vin, en_low, rl, c, STEP_ON_STOP, EN_EDGE)
        } else {
            step_off_bench(plan, nodes, vin, en_low, rl, c, STEP_OFF_T_ON, STEP_OFF_STOP)
        };
        let p = run(&b)?;
        let y = p.get("v(vout)").cloned().unwrap_or_default();
        let v = tail(&y);
        let is_on = if turn_on { v > 0.4 * vin } else { v > 0.5 * vin };
        if is_on {
            on_side = c;
        } else {
            off_side = c;
        }
    }
    if on_side > 0.0 && off_side > 0.0 {
        Ok(Some((on_side * off_side).sqrt()))
    } else {
        Ok(Some(0.5 * (on_side + off_side)))
    }
}

/// Current through the series resistor over the limit bench: (I at the short, I at V_S = half VIN).
fn limit_currents(p: &Plot, rs: f64, vin: f64) -> Option<(f64, f64)> {
    let vo = p.get("v(vout)")?;
    let vs = p.get("v(vs)")?;
    if vo.len() != vs.len() || vo.len() != p.x.len() {
        return None;
    }
    let cur: Vec<f64> = vo.iter().zip(vs).map(|(a, b)| (a - b) / rs).collect();
    let ishort = tail(&cur);
    // V_S = 0.5 VIN on the 0.9 VIN -> 0 ramp that starts at 2.5 ms and lasts 2 ms: t = 3.389 ms
    let imid = value_at(&p.x, &cur, 2.5e-3 + (0.4 / 0.9) * 2.0e-3)?;
    (ishort > 0.0).then_some((ishort, imid))
}

fn sig3(x: f64) -> f64 {
    if !x.is_finite() || x == 0.0 {
        return x;
    }
    format!("{x:.3e}").parse().unwrap_or(x)
}

/// "4.7 µ" style number (3 significant digits, SI prefix).
fn eng3(x: f64) -> String {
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
    let s = if v.abs() >= 100.0 {
        format!("{v:.0}")
    } else if v.abs() >= 10.0 {
        format!("{v:.1}")
    } else {
        format!("{v:.2}")
    };
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
    format!("{s} {}", pre[(e + 5) as usize])
}

/// A value with its unit: "1.24 V", "581 mV", "76.6 µs" (eng3 gives the SI prefix, so the unit follows it).
fn unit3(x: f64, u: &str) -> String {
    let e = eng3(x);
    let t = e.trim().to_string();
    let prefixed = t.chars().last().map_or(false, |c| c.is_ascii_alphabetic() || c == 'µ');
    if prefixed {
        format!("{t}{u}")
    } else {
        format!("{t} {u}")
    }
}

fn geo(xs: &[f64]) -> f64 {
    let ok: Vec<f64> = xs.iter().cloned().filter(|x| *x > 0.0 && x.is_finite()).collect();
    if ok.is_empty() {
        return 0.0;
    }
    (ok.iter().map(|x| x.ln()).sum::<f64>() / ok.len() as f64).exp()
}

/// Worst normalised error and the raw measurement errors, accumulated over the figures.
struct Score {
    worst: f64,
    max_rel: f64,
    worst_key: String,
}

impl Score {
    fn new() -> Score {
        Score { worst: 0.0, max_rel: 0.0, worst_key: String::new() }
    }
    fn add(&mut self, key: &str, eng: f64, vend: f64, limit: f64) {
        if !(eng.is_finite() && vend.is_finite()) || vend.abs() < 1e-12 {
            return;
        }
        let e = ((eng - vend) / vend).abs();
        let r = e / limit;
        if r > self.worst {
            self.worst = r;
            self.worst_key = key.to_string();
        }
        if e > self.max_rel {
            self.max_rel = e;
        }
    }
}

// ------------------------------------------------------------------------------------------------------ fit

struct AtSupply {
    en_low: bool,
    on: OnMeas,
    ton: f64,
    toff: f64,
    /// current limit: (short current at R_ILIM, current at half VIN, short current at R_ILIM / 2 when the part has an
    /// ILIM pin: the 1 / R check)
    ilim: Option<(f64, f64, Option<f64>)>,
}

/// One measurement pass at a supply: on state and rise, both enable thresholds, the current limit.
fn measure_at(rig: &mut PinRig, plan: &Plan, nodes: &[String], vin: f64, en_low: bool, iload: f64) -> Result<Option<AtSupply>, NgFail> {
    let Some(on) = measure_on(rig, plan, nodes, vin, en_low, iload)? else {
        return Ok(None);
    };
    let (ton, toff) = if plan.gate {
        // gate input: the gate voltage above VIN at which the output is within 1 % of VIN, from a DC gate sweep
        let Some(th) = measure_gate_threshold(rig, plan, nodes, vin, vin / 1e-2)? else {
            return Ok(None);
        };
        (th, th)
    } else {
        let rl = vin / 1e-2;
        let Some(ton) = bisect_en(plan, nodes, vin, en_low, rl, true, |b| run_vendor(rig, b))? else {
            return Ok(None);
        };
        let Some(toff) = bisect_en(plan, nodes, vin, en_low, rl, false, |b| run_vendor(rig, b))? else {
            return Ok(None);
        };
        (ton, toff)
    };
    let rs = (vin / I_LIM_RANGE).max(R_SERIES_MAX);
    let with_pin = plan.ilim.is_some();
    let p = run_vendor(rig, &limit_bench(plan, nodes, vin, en_low, rs, with_pin.then_some(R_ILIM)))?;
    let lim = limit_currents(&p, rs, vin).and_then(|(ishort, imid)| {
        let unlim = vin / (on.ron + rs);
        (ishort < LIMIT_SHARE * unlim).then_some((ishort, imid))
    });
    let ilim = match lim {
        Some((ishort, imid)) if with_pin => {
            // the same short through half the ILIM resistor: a limit proportional to 1 / R doubles
            let p2 = run_vendor(rig, &limit_bench(plan, nodes, vin, en_low, rs, Some(R_ILIM_HALF)))?;
            let half = limit_currents(&p2, rs, vin).map(|q| q.0);
            Some((ishort, imid, half))
        }
        Some((ishort, imid)) => Some((ishort, imid, None)),
        None => None,
    };
    Ok(Some(AtSupply { en_low, on, ton, toff, ilim }))
}

/// Try to find the enable polarity and the working supplies at one load current: for each supply the EN step to the
/// high level and to the low level is run; the polarity that turns the output on is kept.
fn detect(rig: &mut PinRig, plan: &Plan, nodes: &[String], iload: f64) -> Result<(Option<bool>, Vec<(f64, OnMeas)>), NgFail> {
    let rl = |v: f64| v / iload;
    let mut pol: Option<bool> = None;
    let mut out: Vec<(f64, OnMeas)> = vec![];
    if plan.gate {
        // a gate input has no polarity to find: the gate is driven above VIN. The first four working supplies are
        // enough for the fit pair (the first and the one closest to 1.5x).
        for &v in &SUPPLIES {
            if let Some(m) = measure_on(rig, plan, nodes, v, false, iload)? {
                out.push((v, m));
                if out.len() >= 4 {
                    break;
                }
            }
        }
        return Ok((Some(false), out));
    }
    for &v in &SUPPLIES {
        if let Some(low) = pol {
            if let Some(m) = measure_on(rig, plan, nodes, v, low, iload)? {
                out.push((v, m));
            }
            continue;
        }
        for low in [false, true] {
            // a quick step test before the full on bench: the on bench runs the same step
            let b = step_on_bench(plan, nodes, v, low, rl(v), en_levels(plan, low, v).0, STEP_ON_STOP, EN_EDGE);
            let p = run_vendor(rig, &b)?;
            let y = p.get("v(vout)").cloned().unwrap_or_default();
            if tail(&y) > 0.4 * v {
                pol = Some(low);
                if let Some(m) = measure_on(rig, plan, nodes, v, low, iload)? {
                    out.push((v, m));
                }
                break;
            }
        }
    }
    Ok((pol, out))
}

/// The gate-input threshold bench: the supply at `vin`, the output loaded at `rl`, and the gate swept from 0 V to
/// VIN + GATE_SWEEP_OVER in GATE_SWEEP_STEP steps (a DC sweep: the pure MOSFET power-stage models have a clean
/// operating point at every gate voltage, and a DC sweep avoids the slow transients at a gate just above threshold).
fn gate_sweep_bench(plan: &Plan, nodes: &[String], vin: f64, rl: f64) -> Bench {
    let mut els = common_els(plan, nodes, Some(rl), None);
    els.push(El::V { name: "VIN".into(), p: "vin".into(), n: "0".into(), src: Src::Dc(vin) });
    // a separate source for the gate, so the sweep is over the gate voltage itself; the control node is "en"
    els.push(El::V { name: "VG".into(), p: "en".into(), n: "0".into(), src: Src::Dc(0.0) });
    els.push(El::Dut { nodes: nodes.to_vec() });
    Bench { name: "switch gate sweep".into(), els, ana: Ana::Dc { src: "VG".into(), start: 0.0, stop: vin + GATE_SWEEP_OVER, step: GATE_SWEEP_STEP }, reltol: 1e-4 }
}

/// The gate voltage above VIN at which the output reaches GATE_ON_SHARE of VIN, on the gate sweep: the crossing is
/// linearly interpolated between the two sweep steps that bracket it. `None` when the gate never turns the switch on.
fn measure_gate_threshold(rig: &mut PinRig, plan: &Plan, nodes: &[String], vin: f64, rl: f64) -> Result<Option<f64>, NgFail> {
    let p = run_vendor(rig, &gate_sweep_bench(plan, nodes, vin, rl))?;
    let y = p.get("v(vout)").cloned().unwrap_or_default();
    if y.len() != p.x.len() || y.is_empty() {
        return Ok(None);
    }
    let target = GATE_ON_SHARE * vin;
    for i in 1..y.len() {
        if y[i - 1] < target && y[i] >= target && p.x[i] > p.x[i - 1] {
            let g = p.x[i - 1] + (p.x[i] - p.x[i - 1]) * (target - y[i - 1]) / (y[i] - y[i - 1]);
            return Ok(Some(g - vin));
        }
    }
    Ok(None)
}

/// Low-side on-resistance of a gate-input switch, at `vin`: the load runs from VIN into the switch node, GATEL is
/// driven GATE_DRIVE above VIN and GATEH is at 0 V. `None` when the low-side bench does not settle or the model does
/// not run it (the low side is not part of the block, so this figure is reported only when measured).
fn measure_low_side(rig: &mut PinRig, plan: &Plan, nodes: &[String], vin: f64) -> Result<Option<f64>, NgFail> {
    let Some(gatel) = plan.gatel else { return Ok(None) };
    let mut n = nodes.to_vec();
    n[gatel] = "gl".into();
    let rl = GATE_LS_LOAD;
    let stop = 1e-3;
    let mut els = common_els(plan, &n, None, None);
    els.push(El::V { name: "VIN".into(), p: "vin".into(), n: "0".into(), src: Src::Dc(vin) });
    els.push(El::R { name: "RLS".into(), a: "vin".into(), b: "vout".into(), r: rl });
    els.push(El::V { name: "VGH".into(), p: "en".into(), n: "0".into(), src: Src::Dc(0.0) });
    els.push(El::V { name: "VGL".into(), p: "gl".into(), n: "0".into(), src: Src::Pulse { v1: 0.0, v2: vin + GATE_DRIVE, td: 0.2e-3, tr: EN_EDGE, pw: stop, per: 2.0 * stop } });
    els.push(El::Dut { nodes: n });
    let b = Bench { name: "switch low side".into(), els, ana: Ana::Tran { step: GATE_ON_STEP, stop }, reltol: 1e-4 };
    let p = run_vendor(rig, &b)?;
    let y = p.get("v(vout)").cloned().unwrap_or_default();
    if y.len() < 8 {
        return Ok(None);
    }
    let vsw = tail(&y);
    let i = (vin - vsw) / rl;
    Ok((i > 1e-3 && vsw > 1e-6).then_some(vsw / i))
}

/// Operating-point bench for a gate-input switch: the supply at `vin`, the gate at `gate` volts, an optional load and
/// extra elements. Used when the vendor model cannot run a transient (its body diode stops the first step).
fn gate_op_bench(plan: &Plan, nodes: &[String], vin: f64, gate: f64, rl: Option<f64>, extra: Vec<El>) -> Bench {
    let mut els = common_els(plan, nodes, rl, None);
    els.push(El::V { name: "VIN".into(), p: "vin".into(), n: "0".into(), src: Src::Dc(vin) });
    els.push(El::V { name: "VG".into(), p: "en".into(), n: "0".into(), src: Src::Dc(gate) });
    els.extend(extra);
    els.push(El::Dut { nodes: nodes.to_vec() });
    Bench { name: "switch gate operating point".into(), els, ana: Ana::Op, reltol: 1e-4 }
}

/// On-resistance from the operating point with the gate at VIN + GATE_DRIVE and a load of `iload`: `None` when the
/// output does not turn on.
fn measure_on_dc(rig: &mut PinRig, plan: &Plan, nodes: &[String], vin: f64, iload: f64) -> Result<Option<f64>, NgFail> {
    let rl = vin / iload;
    let p = run_vendor(rig, &gate_op_bench(plan, nodes, vin, vin + GATE_DRIVE, Some(rl), vec![]))?;
    let Some(vout) = val(&p, "v(vout)") else { return Ok(None) };
    if vout <= 0.7 * vin {
        return Ok(None);
    }
    let i = vout / rl;
    if i <= 1e-7 || vin - vout <= 0.0 {
        return Ok(None);
    }
    Ok(Some((vin - vout) / i))
}

/// Short-circuit current from the operating point with the output into the series resistor to ground: `None` when the
/// current is the ohmic one (no current limit).
fn measure_short_dc(rig: &mut PinRig, plan: &Plan, nodes: &[String], vin: f64, ron: f64) -> Result<Option<f64>, NgFail> {
    let rs = (vin / I_LIM_RANGE).max(R_SERIES_MAX);
    let extra = vec![El::R { name: "RS".into(), a: "vout".into(), b: "vs".into(), r: rs }, El::V { name: "VS".into(), p: "vs".into(), n: "0".into(), src: Src::Dc(0.0) }];
    let p = run_vendor(rig, &gate_op_bench(plan, nodes, vin, vin + GATE_DRIVE, None, extra))?;
    let Some(vout) = val(&p, "v(vout)") else { return Ok(None) };
    let ishort = vout / rs;
    let unlim = vin / (ron + rs);
    Ok((ishort > 0.0 && ishort < LIMIT_SHARE * unlim).then_some(ishort))
}

/// A gate-input power stage fitted at DC only. Some vendor power-stage models cannot run a transient at all: ngspice
/// stops the first step on the model's body diode, while its operating points and gate sweeps run. Ron comes from the
/// operating point with the gate at VIN + GATE_DRIVE, the threshold from the gate sweep, the short-circuit current
/// from the operating point into the series resistor; the rise time cannot be measured, and the record names the
/// `t_rise` it assumes.
fn fit_gate_dc(job: &EquivJob, plan: &Plan, rig: &mut PinRig, why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
    let nodes = plan.nodes();
    let iload = LOAD_CURRENTS[0];
    let mut sup: Vec<(f64, f64)> = vec![];
    for &v in &SUPPLIES {
        if let Some(ron) = measure_on_dc(rig, plan, &nodes, v, iload)? {
            sup.push((v, ron));
            if sup.len() >= 4 {
                break;
            }
        }
    }
    if sup.is_empty() {
        *why = Some("switch: the gate input does not turn the output on at an operating point from 0.9 V to 48 V".into());
        return Ok(None);
    }
    let for_pair: Vec<(f64, OnMeas)> = sup.iter().map(|(v, r)| (*v, OnMeas { ron: *r, vout: 0.0, rise: 0.0, rise_stop: 0.0 })).collect();
    let (i1, i2) = pick_pair(&for_pair);
    let v1 = sup[i1].0;
    let rl = |v: f64| v / iload;
    let Some(t1) = measure_gate_threshold(rig, plan, &nodes, v1, rl(v1))? else {
        *why = Some(format!("switch: the gate sweep does not turn the output on at {v1} V"));
        return Ok(None);
    };
    let mut pts: Vec<(f64, f64, f64)> = vec![(v1, sup[i1].1, t1)];
    if let Some(k) = i2 {
        let v = sup[k].0;
        if let Some(t) = measure_gate_threshold(rig, plan, &nodes, v, rl(v))? {
            pts.push((v, sup[k].1, t));
        }
    }
    let ron = geo(&pts.iter().map(|q| q.1).collect::<Vec<_>>());
    let von = geo(&pts.iter().map(|q| q.2).collect::<Vec<_>>());
    let lim = measure_short_dc(rig, plan, &nodes, v1, ron).ok().flatten();
    let mut score = Score::new();
    for (v, r, t) in &pts {
        score.add(&format!("Ron at {v} V"), ron, *r, LIM_RON);
        score.add(&format!("gate threshold at {v} V"), von, *t, LIM_VTH);
    }
    let ron_txt = pts.iter().map(|q| format!("{}Ohm at {} V", eng3(q.1).trim(), q.0)).collect::<Vec<_>>().join(", ");
    let ton_txt = pts.iter().map(|q| eng3(q.2)).collect::<Vec<_>>().join(" / ");
    let ilim_txt = match lim {
        Some(i) => format!("internal current limit {}", eng3(i)),
        None => "no current limit (none up to about 10 A)".to_string(),
    };
    let worst_txt = if score.worst_key.is_empty() { "in limit".to_string() } else { score.worst_key.clone() };
    let over = score.worst > 1.0 + 1e-9;
    // user text (`how`, at most 240 characters) and its long version (`detail`)
    let detail = format!(
        "switch (gate-input power stage): Ron {ron_txt}, high-side gate threshold {ton_txt} V above VIN (no hysteresis), rise time not measured (the vendor model's transient stops at t = 0 on its body diode); t_rise {} assumed, {ilim_txt}, the low-side switch (GATEL to GND) is not modelled; fitted against the vendor model at the DC operating points and gate sweeps at a {} mA load, worst error {:.0} % of its limit ({worst_txt}). Not modelled: gate threshold hysteresis, output discharge, fault flag, current monitor.",
        eng3(GATE_T_RISE_DEFAULT).trim(),
        (iload * 1e3).round(),
        score.worst * 100.0,
    );
    let (v0, r0, t0) = pts[0];
    let mut ht = HowText::new("Measured on the vendor model");
    ht.figure(format!("on-resistance {} at {} V", unit3(r0, "Ohm"), v0));
    ht.figure(format!("gate threshold {} above VIN", unit3(t0, "V")));
    match lim {
        Some(i) => ht.figure(format!("current limit {}", unit3(i, "A"))),
        None => ht.figure(format!("no current limit to {} A", eng3(I_LIM_RANGE).trim())),
    };
    if over {
        ht.figure("over the limit");
    }
    ht.assumed(format!("rise time {}, {} mA load", unit3(GATE_T_RISE_DEFAULT, "s"), (iload * 1e3).round()));
    ht.not_modelled("low-side switch");
    let how = ht.how();
    let mut params: BTreeMap<String, f64> = BTreeMap::new();
    params.insert("ron".into(), sig3(ron));
    params.insert("von".into(), sig3(von));
    params.insert("von_ref".into(), 1.0);
    params.insert("t_rise".into(), sig3(GATE_T_RISE_DEFAULT));
    params.insert("qod".into(), 0.0);
    if let Some(i) = lim {
        params.insert("ilim".into(), sig3(i));
    }
    let mut pjson = serde_json::Map::new();
    for (k, v) in &params {
        pjson.insert(k.clone(), serde_json::json!(v));
    }
    Ok(Some(EquivOut {
        id: job.id.clone(),
        mpn: job.mpn.clone(),
        kind: job.kind.clone(),
        status: "fit".into(),
        family: "switch".into(),
        equiv: Some(serde_json::json!({ "type": "loadsw", "variant": "loadsw", "p": pjson, "pins": plan.map })),
        err: sig3(score.worst.max(1e-9)),
        max: sig3(score.max_rel.max(1e-9)),
        band: (0.0, 0.0),
        limit: 1.0,
        over_limit: over,
        how,
        detail,
        ..Default::default()
    }))
}

/// Fit supply and holdout supply: the first working one and the working one 1.25x to 1.75x apart (closest to 1.5x).
fn pick_pair(sup: &[(f64, OnMeas)]) -> (usize, Option<usize>) {
    let primary = 0;
    let mut second = None;
    let mut best = f64::INFINITY;
    for k in 1..sup.len() {
        let r = sup[primary].0 / sup[k].0;
        if (1.25..=1.75).contains(&r) && (r - 1.5).abs() < best {
            best = (r - 1.5).abs();
            second = Some(k);
        }
    }
    if second.is_none() {
        for k in 1..sup.len() {
            let r = sup[primary].0 / sup[k].0;
            if (1.1..=2.5).contains(&r) && (r - 1.5).abs() < best {
                best = (r - 1.5).abs();
                second = Some(k);
            }
        }
    }
    (primary, second)
}

fn fit_switch(job: &EquivJob, rig: &mut PinRig, pins: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
    // The switch benches are built for the converted deck: these PSpice-style behavioural models (E/G/TABLE blocks,
    // internal latches and charge pumps) are slow or fail their timestep when ngspice runs the vendor text as written.
    // The vendor text is still tried first by the caller, capped at a short timeout per bench and kept only when it
    // fits within its limit; anything else returns a non-fatal error so the caller goes on to the converted deck
    // instead of stopping at the N-port.
    let raw = rig.mode == crate::ng::Mode::Ltpsa;
    let saved = rig.timeout;
    if raw {
        rig.timeout = saved.min(std::time::Duration::from_secs(8));
    }
    let r = fit_switch_deck(job, rig, pins, why);
    if raw {
        rig.timeout = saved;
        return match r {
            Ok(Some(o)) if within(&o) => Ok(Some(o)),
            Ok(Some(_)) => Err(fail("switch: the vendor text fits only over its limit; the converted deck is tried next")),
            Ok(None) => Err(fail("switch: the vendor text did not fit; the converted deck is tried next")),
            Err(e) => Err(e),
        };
    }
    r
}

fn fit_switch_deck(job: &EquivJob, rig: &mut PinRig, pins: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
    let plan = match plan_of(pins) {
        Ok(p) => p,
        Err(r) => {
            *why = Some(format!("switch: {r}"));
            return Ok(None);
        }
    };
    let nodes = plan.nodes();
    // enable polarity and the working supplies; a part whose current limit is under 100 mA is measured at 10 mA
    let (mut iload, mut en_low, mut sup) = (LOAD_CURRENTS[0], false, vec![]);
    if plan.gate {
        // a gate-input power stage whose vendor model cannot run a transient (its body diode stops the first step)
        // is fitted at DC only: operating points and gate sweeps
        match detect(rig, &plan, &nodes, iload) {
            Ok((_, s)) => sup = s,
            Err(_) => return fit_gate_dc(job, &plan, rig, why),
        }
        if sup.is_empty() {
            return fit_gate_dc(job, &plan, rig, why);
        }
    } else {
        for il in LOAD_CURRENTS {
            let (pol, s) = detect(rig, &plan, &nodes, il)?;
            if let (Some(low), true) = (pol, !s.is_empty()) {
                iload = il;
                en_low = low;
                sup = s;
                break;
            }
        }
        if sup.is_empty() {
            *why = Some("switch: no supply from 0.9 V to 48 V turns the output on at a 10 mA or 100 mA load".into());
            return Ok(None);
        }
    }
    let (i1, i2) = pick_pair(&sup);
    let v1 = sup[i1].0;
    let v2 = i2.map(|k| sup[k].0);
    let Some(m1) = measure_at(rig, &plan, &nodes, v1, en_low, iload)? else {
        *why = Some(format!("switch: at {v1} V the output does not switch at the EN steps or the load is not driven"));
        return Ok(None);
    };
    let m2 = match v2 {
        Some(v) => measure_at(rig, &plan, &nodes, v, en_low, iload)?,
        None => None,
    };
    // the low-side switch of a gate-input power stage is not part of the block: measure its on-resistance on the same
    // bench for the record (a failed bench only leaves the figure out)
    let ron_ls = if plan.gate { measure_low_side(rig, &plan, &nodes, v1).ok().flatten() } else { None };
    if m1.ton < 0.02 || m1.toff < 0.02 {
        *why = Some(format!("switch: the enable does not switch the output at {v1} V (always on, or no threshold to fit)"));
        return Ok(None);
    }
    let mut pts: Vec<(f64, &AtSupply)> = vec![(v1, &m1)];
    if let (Some(m), Some(v)) = (&m2, v2) {
        pts.push((v, m));
    }
    let mut score = Score::new();

    // fitted parameters: geometric mean of RON, turn-on threshold and current limit; mean hysteresis
    let ron = geo(&pts.iter().map(|q| q.1.on.ron).collect::<Vec<_>>());
    let von = geo(&pts.iter().map(|q| q.1.ton).collect::<Vec<_>>());
    let sign = if en_low { 1.0 } else { -1.0 };
    let hys_i: Vec<f64> = pts.iter().map(|q| ((q.1.toff - q.1.ton) * sign).max(0.0)).collect();
    let hys_zero = hys_i.iter().all(|h| *h < 2e-3);
    let von_hys = if hys_zero { 0.0 } else { hys_i.iter().sum::<f64>() / hys_i.len() as f64 };
    let rise_pts: Vec<f64> = pts.iter().map(|q| q.1.on.rise).filter(|r| *r > 0.0).collect();
    let rise_v = geo(&rise_pts);
    let lim_pts: Vec<(f64, f64, Option<f64>)> = pts.iter().filter_map(|q| q.1.ilim).collect();
    let with_pin = plan.ilim.is_some();
    // the e-fuse block's ILIM law is I = k / R: only a model whose limit doubles when the resistor halves is mapped
    // onto it (the e-fuse parts with a current-mirror ILIM pin). A limit that is not proportional to 1 / R (a fixed
    // internal limit, or an ILIM pin that sets the limit another way) is a fixed `ilim` at the bench resistor
    let ratios: Vec<f64> = lim_pts.iter().filter_map(|(s, _, h)| h.map(|hh| hh / s)).collect();
    let k_over_r = with_pin && !lim_pts.is_empty() && !ratios.is_empty() && ratios.iter().all(|r| (1.55..=2.6).contains(r));
    let efuse = k_over_r;
    let variant: &'static str = if efuse { "efuse" } else { "loadsw" };
    let map: Vec<usize> = if efuse { plan.map.clone() } else { vec![plan.vin, plan.vout, plan.en, plan.gnd] };
    let ilim_fit = if lim_pts.is_empty() { None } else { Some(geo(&lim_pts.iter().map(|q| q.0).collect::<Vec<_>>())) };

    let mut params: BTreeMap<String, f64> = BTreeMap::new();
    params.insert("ron".into(), sig3(ron));
    params.insert("von".into(), sig3(von));
    if rise_v == 0.0 {
        // the rise was faster than the bench time step: a short ramp, and no rise error is scored
        params.insert("t_rise".into(), 1e-6);
    }
    if von_hys > 1e-6 {
        params.insert("von_hys".into(), sig3(von_hys));
    }
    if en_low {
        params.insert("en_low".into(), 1.0);
    }
    if plan.gate {
        // the gate input turns the pass switch on when it stands `von` above VIN (the ON comparator against VIN)
        params.insert("von_ref".into(), 1.0);
    }
    params.insert("qod".into(), 0.0);
    if let Some(i) = ilim_fit {
        if efuse {
            params.insert("k_ilim".into(), sig3(i * R_ILIM));
        } else {
            params.insert("ilim".into(), sig3(i));
        }
    }
    // rise time: fit the engine's own 10-90 % rise to the geometric mean of the measured ones (the engine ramp is
    // linear in t_rise: two correction passes are enough), then the engine's rise at each supply is that target
    let mut t_rise = if rise_v > 0.0 { (rise_v / 0.61).clamp(1e-8, 1.0) } else { 0.0 };
    let mut eng_rise = rise_v;
    if rise_v > 0.0 {
        let b = on_bench(&plan, &nodes, v1, en_low, v1 / iload, m1.on.rise_stop);
        params.insert("t_rise".into(), sig3(t_rise));
        for _ in 0..3 {
            let Ok(p) = engine_run(&b, variant, &params, &map) else { break };
            let y = p.get("v(vout)").cloned().unwrap_or_default();
            let v = tail(&y);
            let r = match (crossing(&p.x, &y, 0.1 * v, true), crossing(&p.x, &y, 0.9 * v, true)) {
                (Some(a), Some(b)) if b > a => b - a,
                _ => 0.0,
            };
            if r <= 0.0 {
                break;
            }
            eng_rise = r;
            let k = rise_v / r;
            if (k - 1.0).abs() < 0.003 {
                break;
            }
            t_rise = (t_rise * k).clamp(1e-8, 1.0);
            params.insert("t_rise".into(), sig3(t_rise));
        }
    }

    // ---- error: the fitted block against the vendor model on the same benches
    for (v, m) in &pts {
        score.add(&format!("Ron at {v} V"), ron, m.on.ron, LIM_RON);
        if plan.gate {
            // gate input: one threshold (above VIN), no hysteresis
            score.add(&format!("gate threshold at {v} V"), von, m.ton, LIM_VTH);
        } else {
            score.add(&format!("turn-on at {v} V"), von, m.ton, LIM_VTH);
            let toff_e = if en_low { von + von_hys } else { von - von_hys };
            score.add(&format!("turn-off at {v} V"), toff_e, m.toff, LIM_VTH);
            let h = ((m.toff - m.ton) * sign).max(0.0);
            if !hys_zero && h >= 2e-3 {
                score.add(&format!("enable hysteresis at {v} V"), von_hys, h, LIM_HYS);
            }
        }
        if rise_v > 0.0 {
            score.add(&format!("rise time at {v} V"), eng_rise, m.on.rise, LIM_RISE);
        }
        if let (Some((ishort, imid, _)), Some(lim)) = (m.ilim, ilim_fit) {
            score.add(&format!("current limit (short) at {v} V"), lim, ishort, LIM_ILIM);
            // the block's ohmic current at half VIN, clamped at its limit
            let rs = (v / I_LIM_RANGE).max(R_SERIES_MAX);
            let ohmic = (0.5 * v) / (ron + rs);
            score.add(&format!("current limit (half VIN) at {v} V"), lim.min(ohmic), imid, LIM_ILIM);
        }
    }

    // ---- record
    let ron_txt = pts.iter().map(|q| format!("{}Ohm at {} V", eng3(q.1.on.ron).trim(), q.0)).collect::<Vec<_>>().join(", ");
    let ton_txt = pts.iter().map(|q| eng3(q.1.ton)).collect::<Vec<_>>().join(" / ");
    let toff_txt = pts.iter().map(|q| eng3(q.1.toff)).collect::<Vec<_>>().join(" / ");
    let rise_txt = if rise_v > 0.0 {
        if plan.gate {
            // a gate-input stage: both measured rises, and the t_rise fitted to their geometric mean
            let mut s = format!("10-90 % rise {} at {} V", eng3(m1.on.rise), v1);
            if let (Some(m), Some(v)) = (&m2, v2) {
                s.push_str(&format!(", {} at {} V", eng3(m.on.rise), v));
            }
            format!("{s} (t_rise {})", eng3(t_rise))
        } else {
            format!("10-90 % rise {} at {} V (t_rise {})", eng3(rise_v), v1, eng3(t_rise))
        }
    } else {
        "rise time not measured".into()
    };
    let ilim_txt = match ilim_fit {
        Some(i) if efuse => format!("current limit {} on an ILIM pin (R_ILIM {}; k_ilim {})", eng3(i), eng3(R_ILIM).trim(), eng3(i * R_ILIM).trim()),
        Some(i) if with_pin => format!("internal current limit {} at R_ILIM {} (the limit does not follow 1/R, so the ILIM pin is not modelled)", eng3(i), eng3(R_ILIM).trim()),
        Some(i) => format!("internal current limit {}", eng3(i)),
        None if with_pin => format!("no current limit up to about {} A (ILIM pin not modelled)", eng3(I_LIM_RANGE).trim()),
        None => "no current limit (none up to about 10 A)".to_string(),
    };
    let en_txt = if en_low { "active-low enable" } else { "enable" };
    let worst_txt = if score.worst_key.is_empty() { "in limit".to_string() } else { score.worst_key.clone() };
    let over = score.worst > 1.0 + 1e-9;
    // user text (`how`, at most 240 characters) and its long version (`detail`)
    let (v0, m0) = (pts[0].0, pts[0].1);
    let mut assumed: Vec<String> = vec![];
    let mut not_mod: Vec<String> = vec![];
    let mut ht = HowText::new("Measured on the vendor model");
    ht.figure(format!("on-resistance {} at {} V", unit3(m0.on.ron, "Ohm"), v0));
    if plan.gate {
        ht.figure(format!("gate threshold {} above VIN", unit3(m0.ton, "V")));
        if rise_v > 0.0 {
            ht.figure(format!("rise time {}", unit3(rise_v, "s")));
        } else {
            assumed.push("rise time 1 us assumed".into());
        }
        match ilim_fit {
            Some(i) => {
                ht.figure(format!("current limit {}", unit3(i, "A")));
            }
            None => {
                ht.figure(format!("no current limit to {} A", eng3(I_LIM_RANGE).trim()));
            }
        }
        assumed.push(format!("10 V gate drive, 1 us gate edge, {} mA load", (iload * 1e3).round()));
        not_mod.push("low-side switch".into());
    } else {
        ht.figure(format!("{} threshold {}", if en_low { "active-low" } else { "enable" }, unit3(m0.ton, "V")));
        if !hys_zero && !over {
            ht.figure(format!("hysteresis {}", unit3(von_hys, "V")));
        }
        if rise_v > 0.0 {
            ht.figure(format!("rise time {}", unit3(rise_v, "s")));
        } else {
            assumed.push("rise time 1 us assumed".into());
        }
        match ilim_fit {
            Some(i) => {
                ht.figure(format!("current limit {}", unit3(i, "A")));
            }
            None if with_pin => {
                ht.figure(format!("no current limit to {} A", eng3(I_LIM_RANGE).trim()));
            }
            None => {}
        }
        assumed.push(format!("{} mA load, 1 us EN edge", (iload * 1e3).round()));
        if with_pin {
            assumed.push("limit pin 100 kOhm".into());
        }
        not_mod.push("output discharge".into());
    }
    if over {
        ht.figure("over the limit");
    }
    ht.assumed(assumed.join(", "));
    ht.not_modelled(not_mod.join(", "));
    let how = ht.how();
    let detail = if plan.gate {
        let ls_txt = match ron_ls {
            Some(r) => format!("; low-side switch (GATEL to GND, not modelled) Rds(on) {}Ohm at {} V", eng3(r).trim(), v0),
            None => "; the low-side switch (GATEL to GND) is not modelled".to_string(),
        };
        format!(
            "switch (gate-input power stage): Ron {ron_txt}, high-side gate threshold {ton_txt} V above VIN (no hysteresis), {}, {ilim_txt}{ls_txt}; fitted against the vendor model on the same benches at a {} mA load, worst error {:.0} % of its limit ({worst_txt}). Not modelled: gate threshold hysteresis, output discharge, fault flag, current monitor, external CT capacitor.",
            format!("{rise_txt} after a 1 µs gate edge"),
            (iload * 1e3).round(),
            score.worst * 100.0,
        )
    } else {
        format!(
            "switch ({}): Ron {ron_txt}, {en_txt} threshold {ton_txt} V on / {toff_txt} V off (hysteresis {}), {rise_txt}, {ilim_txt}; fitted against the vendor model on the same benches at a {} mA load, worst error {:.0} % of its limit ({worst_txt}). Not modelled: quick-output-discharge pin, external CT capacitor, fault flag, current monitor, e-fuse fault timer.",
            if efuse { "e-fuse with ILIM pin" } else if ilim_fit.is_some() { "load switch with internal current limit" } else { "load switch" },
            eng3(von_hys).trim(),
            (iload * 1e3).round(),
            score.worst * 100.0,
        )
    };
    let mut pjson = serde_json::Map::new();
    for (k, v) in &params {
        pjson.insert(k.clone(), serde_json::json!(v));
    }
    Ok(Some(EquivOut {
        id: job.id.clone(),
        mpn: job.mpn.clone(),
        kind: job.kind.clone(),
        status: "fit".into(),
        family: "switch".into(),
        equiv: Some(serde_json::json!({ "type": "loadsw", "variant": variant, "p": pjson, "pins": map })),
        err: sig3(score.worst.max(1e-9)),
        max: sig3(score.max_rel.max(1e-9)),
        band: (0.0, 0.0),
        limit: 1.0,
        over_limit: over,
        how,
        detail,
        ..Default::default()
    }))
}

// ------------------------------------------------------------------------------------------------------ family

/// The load-switch, protected-switch and power-mux family (`bspice models equiv --family multi`, `models generic`).
pub struct SwitchFamily;

impl Family for SwitchFamily {
    fn name(&self) -> &'static str {
        "switch"
    }

    fn yields_to_network(&self) -> bool {
        true
    }

    fn applies(&self, job: &EquivJob, pins: &[String]) -> bool {
        if !(3..=64).contains(&pins.len()) || job.kind != "other" {
            return false;
        }
        // the pass-path signature: a supply input (VIN / IN, or VS for a high-side switch), an output (VOUT / OUT) and a
        // ground; or a gate-input switch (a half-bridge power stage): a supply input, a switch node (VSWH / VSW), the
        // high-side gate (GATEH / GH / HG) and a ground. A part without a pass path is not a switch and is left to the
        // network and loading families.
        let (mut has_in, mut has_out, mut has_gnd, mut has_gate, mut has_sw) = (false, false, false, false, false);
        for p in pins {
            let b = base_name(p);
            if matches!(b.as_str(), "VIN" | "IN" | "VS") || numbered(&b, "VIN").is_some() || numbered(&b, "IN").is_some() || numbered(&b, "VS").is_some() {
                has_in = true;
            } else if matches!(b.as_str(), "VOUT" | "OUT") || numbered(&b, "VOUT").is_some() || numbered(&b, "OUT").is_some() {
                has_out = true;
            } else if matches!(b.as_str(), "GND" | "VSS" | "PAD" | "POWERPAD" | "EP") {
                has_gnd = true;
            } else if matches!(b.as_str(), "VSWH" | "VSW" | "PHASE") {
                has_sw = true;
            } else if matches!(b.as_str(), "GATEH" | "GATE_H" | "GH" | "HG") {
                has_gate = true;
            }
        }
        has_in && has_gnd && (has_out || (has_gate && has_sw))
    }

    fn fit(&self, job: &EquivJob, rig: &mut PinRig, pins: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
        fit_switch(job, rig, pins, why)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn limits_match_the_part_class() {
        assert_eq!((LIM_RON, LIM_VTH, LIM_HYS, LIM_RISE, LIM_ILIM), (0.10, 0.02, 0.20, 0.25, 0.15));
    }

    #[test]
    fn a_load_switch_maps_to_the_plain_block() {
        let p = plan_of(&names("GND ON VIN VOUT CT QOD")).unwrap();
        assert_eq!((p.variant, p.ilim, p.en), ("loadsw", None, 1));
        let ns = p.nodes();
        assert_eq!(ns, ["0", "en", "vin", "vout", "fx4", "fx5"]);
        assert_eq!(p.map, [2, 3, 1, 0]);
    }

    #[test]
    fn an_efuse_maps_to_the_efuse_block_and_duplicate_pins_are_one_group() {
        let p = plan_of(&names("dVdT EN_UVLO GND_0 GND_1 ILIM OUT VIN_0 VIN_1")).unwrap();
        assert_eq!((p.variant, p.ilim.is_some()), ("efuse", true));
        let ns = p.nodes();
        assert_eq!(ns, ["fx0", "en", "0", "0", "ilim", "vout", "vin", "vin"]);
        assert_eq!(p.map, [6, 5, 1, 4, 2]);
    }

    #[test]
    fn an_active_low_enable_is_recognised() {
        for (pins, low) in [("GND_0 GND_1 ON_N ST VIN1 VIN2 VOUT_0 VOUT_1", true), ("ENb PAD VIN VOUT GND", true), ("SHDN VIN VOUT GND", true), ("EN VIN VOUT GND", false)] {
            assert_eq!(enable_of(&base_name(pins.split_whitespace().find(|p| ["ON_N", "ENb", "SHDN", "EN"].contains(p)).unwrap())).unwrap().1, low, "{pins}");
        }
    }

    #[test]
    fn a_power_mux_is_fitted_on_its_first_input() {
        // LM66200: VIN1 supplies the switch, VIN2 sits at 0 V
        let p = plan_of(&names("GND_0 GND_1 ON_N ST VIN1 VIN2 VOUT_0 VOUT_1")).unwrap();
        let ns = p.nodes();
        assert_eq!(ns, ["0", "0", "en", "fx3", "vin", "0", "vout", "vout"]);
        assert_eq!(p.vin, 4);
    }

    #[test]
    fn the_other_cohort_shapes_get_a_reason() {
        // a gate driver: no pass path and no enable
        assert!(plan_of(&names("IN+ IN- OUT VCC GND")).is_err());
        // a dual load switch: two channels
        let e = plan_of(&names("CT1 CT2 VOUT1_1 VOUT1_2 VOUT2_1 VOUT2_2 ON1 ON2 VIN1_1 VIN1_2 VBIAS VIN2_1 VIN2_2 GND")).unwrap_err();
        assert!(e.contains("multiple switch channels"), "{e}");
        // TPS2116: two inputs and no enable pin
        let e = plan_of(&names("GND MODE PR1 ST VIN1 VIN2 VOUT_0 VOUT_1")).unwrap_err();
        assert!(e.contains("no enable pin"), "{e}");
        // a hot-swap controller with an external FET: no pass input pin
        let e = plan_of(&names("A C PwPd CP PGHS SET OV STAT IMONBUF ENHS TFLT ENOR VCC FSTP IMON PLIM SENM TINR OUT RVSNM RVSNP BGATE FLTb HGATE GND")).unwrap_err();
        assert!(e.contains("no supply input") || e.contains("no enable"), "{e}");
        // logic gates in the cohort have no ground or supply
        assert!(plan_of(&names("in1 in2 out")).is_err());
    }

    #[test]
    fn a_gate_input_half_bridge_is_a_switch_with_the_gate_above_vin() {
        // BSC0511NDI: VIN VSWH GND GATEH GATEL; the pass path is VIN -> VSWH with GATEH as the gate input, GATEL at 0 V
        let p = plan_of(&names("VIN VSWH GND GATEH GATEL")).unwrap();
        assert!(p.gate);
        assert_eq!((p.variant, p.en, p.vin, p.vout, p.gnd, p.gatel), ("loadsw", 3, 0, 1, 2, Some(4)));
        assert_eq!(p.map, [0, 1, 3, 2]);
        assert_eq!(p.nodes(), ["vin", "vout", "0", "en", "0"]);
        // the gate is driven 10 V above VIN, off at 0 V; a logic enable stays at the lower of VIN and 5 V
        assert_eq!(en_levels(&p, false, 5.0), (15.0, 0.0));
        assert_eq!(en_levels(&Plan { gate: false, ..p.clone() }, false, 5.0), (5.0, 0.0));
        // the Kelvin pin PHASE sits on the switch node; the low-side gate is tied to ground in the benches
        let p = plan_of(&names("VIN VSWH GND GATEH GATEL PHASE")).unwrap();
        assert_eq!(p.nodes(), ["vin", "vout", "0", "en", "0", "vout"]);
        let j = || EquivJob { id: "x".into(), mpn: "X".into(), kind: "other".into(), path: std::path::PathBuf::new(), line: 0, native_only: false, mode: "multi".into() };
        assert!(SwitchFamily.applies(&j(), &names("VIN VSWH GND GATEH GATEL")));
        assert!(SwitchFamily.applies(&j(), &names("VIN VSWH GND GATEH GATEL PHASE")));
        // a gate driver with no pass path is not a switch: AUIR3240 has IN, SW and Vgate but no high-side gate and
        // no pass output; the switch template leaves it to the caller with the no-output reason
        assert!(!SwitchFamily.applies(&j(), &names("Gnd_0 IN Rs SW Vcc Vgate")));
        let e = plan_of(&names("Gnd_0 IN Rs SW Vcc Vgate")).unwrap_err();
        assert!(e.contains("no output pin"), "{e}");
    }

    #[test]
    fn the_one_efuse_with_many_package_pins_is_one_channel() {
        // TPS259830: IN0..IN3 and OUT0..OUT7 are package pins of one e-fuse; EN_UVLO is its one enable
        let pins = names("dVdT/BGATE EN_UVLO GND ILIM IMON IN0 IN1 IN2 IN3 ITIMER NRETRY OUT0 OUT1 OUT2 OUT3 OUT4 OUT5 OUT6 OUT7 OVLO PG RETRY_DLY");
        let p = plan_of(&pins).unwrap();
        assert!(p.roles.iter().filter(|r| **r == Role::Vin).count() == 4, "{:?}", p.roles);
        assert!(p.roles.iter().filter(|r| **r == Role::Vout).count() == 8);
        assert_eq!(p.variant, "efuse");
    }

    /// Run the family on real catalog entries listed in a TSV (id, mpn, kind, path, line, pins): the development
    /// probe. `BSPICE_PROBE_TSV=<file> [BSPICE_PROBE_MPN=substr,substr] cargo test -p bs-models --lib
    /// switch::tests::probe_real_switch -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn probe_real_switch() {
        let Some(models) = std::env::var_os("BSPICE_MODELS") else { return };
        let Some(tsv) = std::env::var_os("BSPICE_PROBE_TSV") else { return };
        let filter: Vec<String> = std::env::var("BSPICE_PROBE_MPN").map(|s| s.split(',').map(|x| x.trim().to_ascii_uppercase()).filter(|x| !x.is_empty()).collect()).unwrap_or_default();
        // BSPICE_PROBE_RANGE=a,b: only the rows [a, b) of the TSV (0-based, header excluded) for parallel runs
        let range: Option<(usize, usize)> = std::env::var("BSPICE_PROBE_RANGE").ok().and_then(|s| {
            let (a, b) = s.split_once(',')?;
            Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
        });
        let text = std::fs::read_to_string(tsv).expect("probe tsv");
        for (row, l) in text.lines().skip(1).enumerate() {
            if let Some((a, b)) = range {
                if row < a || row >= b {
                    continue;
                }
            }
            let c: Vec<&str> = l.split('\t').collect();
            if c.len() < 6 {
                continue;
            }
            let (id, mpn, kind, path, line, pinstr) = (c[0], c[1], c[2], c[3], c[4].parse::<usize>().unwrap_or(0), c[5]);
            if !filter.is_empty() && !filter.iter().any(|f| mpn.to_ascii_uppercase().contains(f.as_str())) {
                continue;
            }
            let pins: Vec<String> = pinstr.split_whitespace().map(str::to_string).collect();
            let path = std::path::PathBuf::from(path);
            let mut lib = crate::parse::Library::with_search(vec![std::path::PathBuf::from(&models).join("library/raw")]);
            lib.load_file(&path);
            let Some(fid) = lib.file_index(&path) else {
                println!("switch {mpn}: no file");
                continue;
            };
            let Some(def) = lib.at_line(fid, line) else {
                println!("switch {mpn}: no definition at line {line}");
                continue;
            };
            let deck = crate::deck::closure_full(&mut lib, def);
            let dialect = lib.files[fid].features.dialect().to_string();
            let conv = crate::convert::convert(&lib, &deck, &dialect);
            let name = mpn.to_string();
            let native = conv.unsupported().is_none();
            let mut modes: Vec<crate::ng::Mode> = vec![];
            if conv.required().is_none() {
                modes.push(crate::ng::Mode::Ltpsa);
            }
            if native {
                modes.push(crate::ng::Mode::Native);
            }
            if modes.is_empty() {
                println!("switch {mpn}: no usable mode");
                continue;
            }
            let job = EquivJob { id: id.into(), mpn: mpn.into(), kind: kind.into(), path: path.clone(), line, native_only: false, mode: "multi".into() };
            let mut fitted = false;
            for mode in modes {
                let (d, m, tag) = match mode {
                    crate::ng::Mode::Ltpsa => (&deck, name.clone(), "raw"),
                    crate::ng::Mode::Native => (&conv.deck, conv.native_name(&name).to_string(), "native"),
                };
                let mut rig = PinRig { deck: d, mode, model: m, nodes: vec!["0".into(); pins.len()], timeout: std::time::Duration::from_secs(25), dead: false, params: vec![], gentle: false };
                let mut why = None;
                let t0 = std::time::Instant::now();
                let short = |s: &str| s.lines().find(|l| !l.trim().is_empty()).unwrap_or("").chars().take(140).collect::<String>();
                match SwitchFamily.fit(&job, &mut rig, &pins, &mut why) {
                    Ok(Some(o)) => {
                        println!("switch {mpn} [{tag}] {:.1}s FIT err={:.3} over={} | {} || {}", t0.elapsed().as_secs_f64(), o.err, o.over_limit, o.how, o.detail);
                        fitted = true;
                        break;
                    }
                    Ok(None) => println!("switch {mpn} [{tag}] {:.1}s none: {}", t0.elapsed().as_secs_f64(), why.unwrap_or_default()),
                    Err(f) => println!("switch {mpn} [{tag}] {:.1}s FAIL {}: {}", t0.elapsed().as_secs_f64(), f.kind, short(&f.message)),
                }
            }
            if !fitted {
                println!("switch {mpn}: no fit");
            }
        }
    }
}
