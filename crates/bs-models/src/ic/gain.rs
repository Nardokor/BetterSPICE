//! Gain amplifiers filed as op-amps: instrumentation, difference, current-sense, fixed-gain and power amplifiers. The follower test
//! cannot accept them (no feedback pin, or stable only above a gain of 3-10); they get a pass test of their own: a differential gain
//! that is finite, linear and the same from both inputs. Also the class check that tells a differential pair from a part whose
//! output merely follows one of its pins (a regulator's reference input).

use super::*;
use std::time::Instant;

/// The smallest differential gain (V/V) a gain stage may read: the INA146 is a true attenuator of 0.1 V/V (data sheet, from memory), the readings below
/// it are amplifiers that are not running.
pub(super) const MIN_GAIN: f64 = 0.09;

/// Half-ranges (V) of the input sweeps, widest first: a gain of 1 shows over 0.2 V, a gain of 1000 only over 2 mV.
pub(super) const VDS: [f64; 3] = [0.2, 0.02, 0.002];

/// What one input sweep of a gain bench shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Reading {
    /// The output does not move (under 2 mV over the sweep): no sensitivity at this bias.
    Flat,
    /// It moves, but not in a straight line or into a rail: the sweep is too wide for the gain (or the part is no gain stage).
    Nonlinear,
    /// A straight line of slope `g` (V/V); the fit at the centre of the sweep is `out0`.
    Linear { g: f64, out0: f64 },
}

/// A gain stage found: pins, supplies, bias and the gain read.
#[derive(Clone, Debug)]
pub(super) struct GainHit {
    pub roles: Vec<&'static str>,
    pub vp: f64,
    pub vn: f64,
    pub cm: f64,
    pub vd: f64,
    /// Gain from the non-inverting input and from the inverting one (V/V; about equal and opposite).
    pub gp: f64,
    pub gn: f64,
    pub out0: f64,
    pub iq: Option<f64>,
}

/// One input of a gain stage swept through `cm ± vd` while the other sits at `cm`; the output on 10 kΩ to ground. Pins without a role
/// float on 1 MΩ to ground; `ref` pins sit on a source at mid-supply (a reference pin), `fb` pins on the output (a feedback or
/// sense pin).
pub(super) fn gain_bench(roles: &[&str], vp: f64, vn: f64, cm: f64, vd: f64, drive_inn: bool) -> Bench {
    let mid = (vp + vn) / 2.0;
    let mut els = vec![vsrc("VP", "bsvp", "0", Src::Dc(vp)), vsrc("VN", "bsvn", "0", Src::Dc(vn))];
    els.push(vsrc("VIN", if drive_inn { "bsinn" } else { "bsinp" }, "0", Src::Dc(cm)));
    els.push(vsrc("VCM", if drive_inn { "bsinp" } else { "bsinn" }, "0", Src::Dc(cm)));
    els.push(res("RL", "bsout", "0", 10e3));
    let mut nodes = vec![];
    let mut tied = false;
    for (i, r) in roles.iter().enumerate() {
        nodes.push(match *r {
            "inp" => "bsinp".to_string(),
            "inn" => "bsinn".to_string(),
            "out" | "fb" => "bsout".to_string(),
            "vp" | "en" => "bsvp".to_string(),
            "vn" => "bsvn".to_string(),
            "gnd" => "0".to_string(),
            "ref" => {
                tied = true;
                "bsref".to_string()
            }
            _ => {
                let n = format!("bsx{i}");
                els.push(res(&format!("RX{i}"), &n, "0", 1e6));
                n
            }
        });
    }
    if tied {
        els.push(vsrc("VREF", "bsref", "0", Src::Dc(mid)));
    }
    els.push(El::Dut { nodes });
    Bench { name: "gain".into(), els, ana: Ana::Dc { src: "VIN".into(), start: cm - vd, stop: cm + vd, step: vd / 4.0 }, reltol: 1e-4 }
}

/// Reads one sweep of `gain_bench`.
pub(super) fn gain_reading(p: &Plot, vp: f64, vn: f64) -> Option<Reading> {
    let vo = p.get("v(bsout)")?;
    let n = p.x.len().min(vo.len());
    if n < 7 || vo[..n].iter().chain(p.x[..n].iter()).any(|t| !t.is_finite()) {
        return None;
    }
    let (lo, hi) = vo[..n].iter().fold((f64::MAX, f64::MIN), |(l, h), &t| (l.min(t), h.max(t)));
    let range = hi - lo;
    // a rail: the sweep ran into the output limit (a high gain drives the output to a rail and holds it there: not insensitive)
    if hi > vp - 0.05 || lo < vn + 0.05 {
        return Some(Reading::Nonlinear);
    }
    if range < 2e-3 {
        return Some(Reading::Flat);
    }
    let nf = n as f64;
    let mx = p.x[..n].iter().sum::<f64>() / nf;
    let my = vo[..n].iter().sum::<f64>() / nf;
    let sxx: f64 = p.x[..n].iter().map(|x| (x - mx) * (x - mx)).sum();
    if sxx <= 0.0 {
        return None;
    }
    let g = p.x[..n].iter().zip(&vo[..n]).map(|(x, y)| (x - mx) * (y - my)).sum::<f64>() / sxx;
    let resid = p.x[..n].iter().zip(&vo[..n]).map(|(x, y)| (y - (my + g * (x - mx))).abs()).fold(0.0, f64::max);
    if resid > 0.03 * range + 5e-4 {
        return Some(Reading::Nonlinear);
    }
    Some(Reading::Linear { g, out0: my })
}

/// Does the model's own text say it is for transient analysis only (`* Note: This model should be used for TRAN analysis only! Do not use for
/// AC or NOISE analysis.`, the LTC2053 chopper)?
pub(super) fn tran_only_text(comments: &[String]) -> bool {
    comments.iter().any(|c| {
        let l = c.to_ascii_lowercase();
        l.contains("tran analysis only") || l.contains("transient analysis only") || l.contains("for tran only") || l.contains("tran only")
    })
}

/// Settling time of one input level of a transient gain bench, and the stretch at its end the output is averaged over (a chopper's ripple
/// is a few hundred microseconds long).
const TRAN_T: f64 = 8e-3;
const TRAN_W: f64 = 1.5e-3;

/// `gain_bench` for a model that is for transient analysis only: the input sits on `cm - vd` for `TRAN_T`, then on `cm + vd` for `TRAN_T`.
pub(super) fn gain_bench_tran(roles: &[&str], vp: f64, vn: f64, cm: f64, vd: f64, drive_inn: bool) -> Bench {
    let mut b = gain_bench(roles, vp, vn, cm, vd, drive_inn);
    for e in b.els.iter_mut() {
        if let El::V { name, src, .. } = e {
            if name == "VIN" {
                *src = Src::Pulse { v1: cm - vd, v2: cm + vd, td: TRAN_T, tr: 1e-6, pw: 3.0 * TRAN_T, per: 8.0 * TRAN_T };
            }
        }
    }
    b.ana = Ana::Tran { step: 5e-6, stop: 2.0 * TRAN_T };
    b
}

/// Mean of `y` over the time window `[t0, t1]` (samples weighted by the step they cover).
fn window_mean(x: &[f64], y: &[f64], t0: f64, t1: f64) -> Option<f64> {
    let n = x.len().min(y.len());
    let (mut sum, mut wsum) = (0.0, 0.0);
    for k in 1..n {
        if x[k] >= t0 && x[k] <= t1 {
            let dt = x[k] - x[k - 1];
            sum += 0.5 * (y[k] + y[k - 1]) * dt;
            wsum += dt;
        }
    }
    (wsum > 0.0).then(|| sum / wsum)
}

/// Reads one transient gain bench: the output averaged over the end of each input level gives the two points of a "sweep".
pub(super) fn gain_reading_tran(p: &Plot, vp: f64, vn: f64, vd: f64) -> Option<(Reading, Option<f64>)> {
    let vo = p.get("v(bsout)")?;
    if p.x.last().copied().unwrap_or(0.0) < 2.0 * TRAN_T * 0.99 || vo.iter().any(|t| !t.is_finite()) {
        return None;
    }
    let lo = window_mean(&p.x, vo, TRAN_T - TRAN_W, TRAN_T)?;
    let hi = window_mean(&p.x, vo, 2.0 * TRAN_T - TRAN_W, 2.0 * TRAN_T)?;
    let iq = p.get("i(vp)").and_then(|i| window_mean(&p.x, i, 2.0 * TRAN_T - TRAN_W, 2.0 * TRAN_T)).map(|i| -i);
    if hi > vp - 0.05 || lo > vp - 0.05 || hi < vn + 0.05 || lo < vn + 0.05 {
        return Some((Reading::Nonlinear, iq));
    }
    if (hi - lo).abs() < 2e-3 {
        return Some((Reading::Flat, iq));
    }
    Some((Reading::Linear { g: (hi - lo) / (2.0 * vd), out0: 0.5 * (hi + lo) }, iq))
}

/// Differential gain of a role assignment on one supply: both inputs swept at the widest `vd` that keeps the output inside the rails;
/// the gains must be about equal and opposite (a differential pair, not one pin of a regulator that happens to move the output).
#[allow(clippy::too_many_arguments)]
pub(super) fn gain_check(w: &mut Worker, deck: &Deck, mode: crate::ng::Mode, name: &str, roles: &[&'static str], vp: f64, vn: f64, cm: f64, deadline: Instant) -> Result<GainHit, bool> {
    let tran = w.tran_only;
    // one sweep (DC) or one pair of input levels (transient): the reading and the supply current at the bias
    let measure = |w: &mut Worker, vd: f64, drive_inn: bool| -> Result<(Option<Reading>, Option<f64>), bool> {
        if tran {
            let b = gain_bench_tran(roles, vp, vn, cm, vd, drive_inn);
            let p = w.run_bench_named(deck, &b, 'X', name, mode).map_err(|(f, _)| {
                debug_log(format!("gain {name}: {roles:?} on {vp}/{vn}: transient failed ({}) {}", f.kind, crate::parse::shorten(&real_error(&f.message), 160)));
                true
            })?;
            Ok(match gain_reading_tran(&p, vp, vn, vd) {
                Some((r, iq)) => (Some(r), iq),
                None => (None, None),
            })
        } else {
            let b = gain_bench(roles, vp, vn, cm, vd, drive_inn);
            let p = w.run_bench_named(deck, &b, 'X', name, mode).map_err(|(f, _)| {
                if !drive_inn {
                    debug_log(format!("gain {name}: {roles:?} on {vp}/{vn}: sweep failed ({}) {}", f.kind, crate::parse::shorten(&real_error(&f.message), 160)));
                }
                true
            })?;
            let rd = gain_reading(&p, vp, vn);
            let iq = match rd {
                Some(Reading::Linear { out0, .. }) if !drive_inn => p.get("i(vp)").and_then(|i| y_at(&p.x, i, cm)).map(|i| (-i - (out0 / 10e3).max(0.0)).abs()),
                _ => None,
            };
            Ok((rd, iq))
        }
    };
    for vd in VDS {
        if w.dead || Instant::now() > deadline {
            return Err(true);
        }
        let (rd, iq0) = measure(w, vd, false)?;
        debug_log(format!("gain {name}: {roles:?} on {vp}/{vn} ±{vd}: {rd:?}{}", if tran { " (transient)" } else { "" }));
        match rd.ok_or(false)? {
            Reading::Flat => return Err(false),
            Reading::Nonlinear => continue,
            Reading::Linear { g: gp, out0 } => {
                // an output that moves by a hundredth of the input is a leak through an amplifier that is not running (PA04 on ±5 V: 0.007 V/V, OPA640 with its
                // pins misread: 0.08 V/V), not a gain
                if gp.abs() * 2.0 * vd < 2e-3 || gp.abs() < MIN_GAIN {
                    return Err(false);
                }
                let (rn, _) = measure(w, vd, true).map_err(|_| true)?;
                debug_log(format!("gain {name}: inverting input ±{vd}: {rn:?} (non-inverting {gp:.4})"));
                let Some(Reading::Linear { g: gn, .. }) = rn else { return Err(false) };
                // equal and opposite within 30 %
                if gp * gn >= 0.0 || (gp + gn).abs() > 0.3 * gp.abs().max(gn.abs()) {
                    return Err(false);
                }
                let iq = if tran { iq0.map(|i| (i - (out0 / 10e3).max(0.0)).abs()) } else { iq0 };
                // an offset of a volt at the input, or amperes of supply current, is a wrong pin order and no gain stage: LM146 read 0.005 V/V with 2.5 V at
                // the output, TS902 0.41 V/V on its standby pin, MAX4147 3.7e21 A, LM318N 8 A. The search goes on.
                if (out0 - cm).abs() > gp.abs().max(gn.abs()) || iq.is_some_and(|i| i > 1.0) {
                    debug_log(format!("gain {name}: {roles:?} on {vp}/{vn}: refused, gain {gp:.4}, output {out0:.3} V at the bias, supply current {iq:?}"));
                    return Err(false);
                }
                return Ok(GainHit { roles: roles.to_vec(), vp, vn, cm, vd, gp, gn, out0, iq });
            }
        }
    }
    Err(false)
}

/// The role lists made from `roles` by giving the free pins (`x`) every combination of open, reference (mid-supply) and feedback
/// (the output), fewest changes first. Pins beyond the first three stay open.
pub(super) fn tie_variants(roles: &[&'static str], free: &[usize]) -> Vec<Vec<&'static str>> {
    let free: Vec<usize> = free.iter().copied().filter(|&i| roles[i] == "x").take(3).collect();
    let mut v: Vec<Vec<&'static str>> = vec![];
    for c in 0..3usize.pow(free.len() as u32) {
        let mut r = roles.to_vec();
        for (k, &i) in free.iter().enumerate() {
            r[i] = match (c / 3usize.pow(k as u32)) % 3 {
                1 => "ref",
                2 => "fb",
                _ => "x",
            };
        }
        v.push(r);
    }
    v.sort_by_key(|r| free.iter().filter(|&&i| r[i] != "x").count());
    v
}

/// Does the follower bench show a straight, scaled copy of the input (slope 0.05 to 0.95 through the middle point)? A fixed-gain stage with
/// its output tied to the inverting pin settles at G / (1 + G) of the input.
pub(super) fn scaled_copy(p: &Plot, mid: f64, vs: f64) -> bool {
    let Some(vo) = p.get("v(bsout)") else { return false };
    let d = if vs < 1.5 { 0.25 } else { 0.5 };
    let y: Vec<Option<f64>> = [-d, 0.0, d].iter().map(|&x| y_at(&p.x, vo, mid + x)).collect();
    let (Some(a), Some(b), Some(c)) = (y[0], y[1], y[2]) else { return false };
    let slope = (c - a) / (2.0 * d);
    (0.05..=0.95).contains(&slope) && ((a + c) / 2.0 - b).abs() < 0.05 * (c - a).abs() + 0.01
}

/// The supplies the gain stage is tried on, in order.
pub(super) const LEVELS: [(f64, f64); 3] = [(5.0, -5.0), (15.0, -15.0), (5.0, 0.0)];

/// Does a gain stage read on a 10 V supply read the same on ±15 V (within 35 % on both inputs)? A power amplifier (Apex PA41, PA78: minimum
/// supply ±15 V and more) or any amplifier run below its supply range shows a small, offset "gain" at ±5 V that has nothing to do with the part;
/// a fixed-gain, instrumentation or current-sense amplifier reads the same on any supply it works on. A reading that cannot be judged (the
/// ±15 V sweep does not converge, shows nothing, the time is up) counts as confirmed: the question is whether to refuse, and a failure to run is no evidence.
fn same_on_higher_supply(w: &mut Worker, deck: &Deck, mode: crate::ng::Mode, name: &str, h: &GainHit, deadline: Instant) -> bool {
    if h.vp - h.vn > 10.5 || h.vn >= 0.0 || w.dead {
        // (a single-supply reading is biased at mid-supply, which ±15 V does not repeat)
        return true;
    }
    match gain_check(w, deck, mode, name, &h.roles, 15.0, -15.0, 0.0, deadline) {
        Ok(h2) => {
            let close = |a: f64, b: f64| (a - b).abs() <= 0.35 * a.abs().max(b.abs());
            let ok = close(h.gp, h2.gp) && close(h.gn, h2.gn);
            debug_log(format!("gain {name}: on ±15 V the gain reads {:.4} / {:.4} (±5 V: {:.4} / {:.4}): {}", h2.gp, h2.gn, h.gp, h.gn, if ok { "same" } else { "refused" }));
            ok
        }
        Err(true) => true,
        // no gain stage at ±15 V is no evidence either: the part may be rated below 15 V (OPA622X2, MAX4363RECAMP lost their pass on it, a 5 V part outside its ratings)
        Err(false) => {
            debug_log(format!("gain {name}: no gain stage on ±15 V (±5 V: {:.4} / {:.4}): not judged", h.gp, h.gn));
            true
        }
    }
}

/// The role lists of the part (conventional pin orders, or the ones the pin-role search found) on every supply: first hit.
pub(super) fn gain_try(w: &mut Worker, deck: &Deck, mode: crate::ng::Mode, name: &str, cands: &[Vec<&'static str>], never: &[usize], levels: &[(f64, f64)], full: bool, deadline: Instant) -> Option<GainHit> {
    let saved = (w.max_level, w.timeout, w.fast_opts);
    // the whole convergence ladder for one pin order that already follows (INA823 needs source stepping), one retry for the search
    w.max_level = if full { u8::MAX } else { 1 };
    w.timeout = w.timeout.min(std::time::Duration::from_secs(if full { 15 } else { 8 }));
    let mut seen: Vec<&Vec<&'static str>> = vec![];
    let mut hit = None;
    'all: for &(vp, vn) in levels {
        seen.clear();
        for roles in cands.iter().take(16) {
            if seen.contains(&roles) {
                continue;
            }
            seen.push(roles);
            // an input or the output missing: no gain stage
            if !["inp", "inn", "out", "vp", "vn"].iter().all(|r| roles.contains(r)) {
                continue;
            }
            // (a pin the name marks as compensation or not connected stays open: tied to the output it makes a local loop and a "gain" of its own)
            let free: Vec<usize> = (0..roles.len()).filter(|&i| roles[i] == "x" && !never.contains(&i)).collect();
            let mut failed = 0;
            for r in tie_variants(roles, &free) {
                match gain_check(w, deck, mode, name, &r, vp, vn, (vp + vn) / 2.0, deadline) {
                    Ok(h) => {
                        debug_log(format!("gain {name}: {r:?} on {vp}/{vn}: gain {:.4} / {:.4} (±{} V)", h.gp, h.gn, h.vd));
                        if !same_on_higher_supply(w, deck, mode, name, &h, deadline) {
                            // an amplifier below its supply range (an Apex PA41 on ±5 V: 1.7 V/V and 0.66 V offset, gone on ±15 V): not its gain
                            failed = 0;
                            continue;
                        }
                        hit = Some(h);
                        break 'all;
                    }
                    // the operating point does not converge whatever hangs on the free pins: the next order
                    Err(true) => failed += 1,
                    Err(false) => failed = 0,
                }
                if failed >= 3 {
                    break;
                }
                if w.dead || Instant::now() > deadline {
                    break 'all;
                }
            }
        }
    }
    (w.max_level, w.timeout, w.fast_opts) = saved;
    hit
}

/// The gain stage of a part whose pins say nothing: supply pins from the quiescent current of each pair, then every input pin swept
/// through ±0.5 V while the others hang on 100 kΩ from mid-supply. A pin whose output moves is an output candidate; the sweeping pin is
/// its non-inverting input when the output rises, the inverting one when it falls. Each (output, +input, -input) goes through `gain_check`.
pub(super) fn gain_scan(w: &mut Worker, deck: &Deck, mode: crate::ng::Mode, name: &str, pins: &[String], deadline: Instant) -> Option<GainHit> {
    let n = pins.len();
    if !(5..=14).contains(&n) || w.dead {
        return None;
    }
    let allow: Vec<Allow> = pins.iter().map(|p| pin_allow(p, Class::Opamp)).collect();
    let can = |i: usize, role: &str| can_role(allow[i], role);
    let saved = (w.max_level, w.timeout, w.fast_opts);
    w.max_level = 0;
    w.fast_opts = true;
    w.timeout = w.timeout.min(std::time::Duration::from_secs(4));
    let mut found = None;
    let mut pairs: Vec<(usize, usize, f64)> = vec![];
    'pairs: for a in 0..n {
        for b in 0..n {
            if a == b || !can(a, "vp") || !can(b, "vn") {
                continue;
            }
            if allow[a] == Allow::Fixed("vp") && allow[b] == Allow::Fixed("vn") {
                pairs.push((a, b, 1e-3));
                continue;
            }
            if w.dead || Instant::now() > deadline {
                break 'pairs;
            }
            if let Some((i, leak)) = supply_current(w, deck, mode, name, n, a, b, 5.0, -5.0) {
                if (1e-7..0.5).contains(&i) {
                    pairs.push((a, b, if leak > 0.2 * i { i * 1e3 } else { i }));
                }
            }
        }
    }
    pairs.sort_by(|x, y| ((x.2 / 1e-3).ln().abs()).partial_cmp(&((y.2 / 1e-3).ln().abs())).unwrap_or(std::cmp::Ordering::Equal));
    pairs.truncate(5);
    // the Analog Devices / Maxim macromodels number the supplies 99 (+) and 50 (-)
    if let (Some(a), Some(b)) = (pins.iter().position(|p| p == "99"), pins.iter().position(|p| p == "50")) {
        pairs.retain(|&(x, y, _)| (x, y) != (a, b));
        pairs.insert(0, (a, b, 1e-3));
    }
    debug_log(format!("gain scan {name}: supply pairs {pairs:?}"));
    let mut checked = 0usize;
    'scan: for &(a, b, _) in &pairs {
        for &(vp, vn) in &[(5.0, -5.0), (15.0, -15.0)] {
            let mut outs: std::collections::BTreeMap<usize, (Vec<usize>, Vec<usize>)> = Default::default();
            for x in 0..n {
                if x == a || x == b || !(can(x, "inp") || can(x, "inn")) {
                    continue;
                }
                if w.dead || Instant::now() > deadline {
                    break 'scan;
                }
                let bn = scan_bench_range(n, a, b, x, vp, vn, false);
                let Ok(p) = w.run_bench_named(deck, &bn, 'X', name, mode) else { continue };
                for (k, sign) in scan_responses(&p, n, a, b, x, 0.05) {
                    if !can(k, "out") {
                        continue;
                    }
                    let e = outs.entry(k).or_default();
                    if sign > 0 && can(x, "inp") {
                        e.0.push(x);
                    } else if sign < 0 && can(x, "inn") {
                        e.1.push(x);
                    }
                }
            }
            debug_log(format!("gain scan {name}: supplies {a}/{b} at {vp}/{vn}: outputs {outs:?}"));
            for (out, (pos, neg)) in outs {
                let touch: Vec<usize> = pos.iter().chain(neg.iter()).copied().collect();
                for &inp in &pos {
                    for &inn in &neg {
                        if checked >= 16 || w.dead || Instant::now() > deadline {
                            break 'scan;
                        }
                        checked += 1;
                        let mut roles: Vec<&'static str> = (0..n).map(|i| if allow[i] == Allow::Fixed("en") { "en" } else if is_ground_name(&pins[i]) { "gnd" } else { "x" }).collect();
                        roles[a] = "vp";
                        roles[b] = "vn";
                        roles[out] = "out";
                        roles[inn] = "inn";
                        roles[inp] = "inp";
                        w.fast_opts = false;
                        w.max_level = 1;
                        // the pins that moved the output are the ones that may need a tie (reference, feedback)
                        let free: Vec<usize> = touch.iter().copied().filter(|&i| i != inp && i != inn).collect();
                        let mut failed = 0;
                        for r in tie_variants(&roles, &free) {
                            match gain_check(w, deck, mode, name, &r, vp, vn, (vp + vn) / 2.0, deadline) {
                                Ok(h) => {
                                    debug_log(format!("gain scan {name}: {r:?} on {vp}/{vn}: gain {:.4} / {:.4} (±{} V)", h.gp, h.gn, h.vd));
                                    if !same_on_higher_supply(w, deck, mode, name, &h, deadline) {
                                        failed = 0;
                                        continue;
                                    }
                                    found = Some(h);
                                    break 'scan;
                                }
                                Err(true) => failed += 1,
                                Err(false) => failed = 0,
                            }
                            if failed >= 3 {
                                break;
                            }
                            if w.dead || Instant::now() > deadline {
                                break 'scan;
                            }
                        }
                        w.fast_opts = true;
                        w.max_level = 0;
                    }
                }
            }
        }
    }
    (w.max_level, w.timeout, w.fast_opts) = saved;
    found
}

/// The outcome of a part that passed as a gain stage: the follower run's status, the measurements of the gain bench.
pub(super) fn gain_outcome(mut o: Outcome, h: &GainHit, pins: &[String]) -> Outcome {
    let g = (h.gp.abs() * h.gn.abs()).sqrt();
    o.m.clear();
    o.m.insert("gain".into(), g);
    o.m.insert("gain_db".into(), 20.0 * g.max(1e-12).log10());
    o.m.insert("gain_range".into(), h.vd);
    o.m.insert("vs".into(), (h.vp - h.vn) / 2.0);
    o.m.insert("vos".into(), h.out0 - h.cm);
    if let Some(i) = h.iq {
        o.m.insert("iq".into(), i);
    }
    if h.vn == 0.0 {
        o.m.insert("single_supply".into(), h.vp);
    }
    o.m.insert("gain_amp".into(), 1.0);
    let role_of = |r: &str| h.roles.iter().position(|x| *x == r).map(|i| pins[i].clone()).unwrap_or_default();
    o.reason = format!(
        "Gain amplifier, not a unity-gain follower: differential gain {g:.3} V/V ({:.1} dB) on {}/{} V (+in {}, -in {}, out {}, +V {}, -V {}). No voltage-feedback fit.",
        20.0 * g.max(1e-12).log10(),
        h.vp,
        h.vn,
        role_of("inp"),
        role_of("inn"),
        role_of("out"),
        role_of("vp"),
        role_of("vn")
    );
    o.fit = None;
    o
}

/// Open-loop bench with the signal on the inverting input: the non-inverting input sits at `cm`, the output feeds back to the inverting
/// input through a huge inductor (DC only), and a 1 V AC source sits in series with the inverting pin on an AC ground.
pub(super) fn openloop_inn_bench(roles: &[&str], vp: f64, vn: f64, cm: f64) -> Bench {
    let ol = |r: &str| -> Option<String> {
        Some(match r {
            "inp" => "bsinp".into(),
            "inn" => "bsinn".into(),
            "out" => "bsout".into(),
            "vp" | "en" => "bsvp".into(),
            "vn" => "bsvn".into(),
            "gnd" => "0".into(),
            _ => return None,
        })
    };
    let (nodes, extra) = pin_nodes(roles, &ol);
    let mut els = vec![vsrc("VP", "bsvp", "0", Src::Dc(vp)), vsrc("VN", "bsvn", "0", Src::Dc(vn))];
    els.push(vsrc("VIN", "bsinp", "0", Src::Dc(cm)));
    els.push(El::L { name: "LFB".into(), a: "bsout".into(), b: "bsq".into(), l: 1e9 });
    els.push(El::C { name: "CFB".into(), a: "bsq".into(), b: "0".into(), c: 1e3 });
    els.push(vsrc("VAC", "bsinn", "bsq", Src::Ac(0.0)));
    els.push(res("RL", "bsout", "0", BENCH_RL.get()));
    els.push(El::Dut { nodes });
    els.extend(extra);
    Bench { name: "openloop_inn".into(), els, ana: Ana::Ac { f1: 1.0, f2: 10.0, ppd: 1 }, reltol: 1e-4 }
}

/// The pin roles of a closed-loop buffer, from the rows of the pin ladder above its subcircuit: `CONNECTIONS INPUT` / `| V+` / `| | VC+` / ...
/// (EL2005) or `connections: input` / `| ground` / `| | positive power supply` / ... (MAX497, MAX498, MAX499). One input and no inverting one, as
/// many rows as pins, both supplies and an output: the vendor's own word that there is no differential pair to look for.
pub(super) fn buffer_roles(comments: &[String], npins: usize) -> Option<Vec<&'static str>> {
    let rows: Vec<String> = comments
        .iter()
        .filter_map(|c| {
            let body = c.trim_start_matches('*');
            let t = body.rsplit('|').next().unwrap_or("").trim().to_ascii_lowercase();
            let t = t.strip_prefix("connections:").or_else(|| t.strip_prefix("connections")).unwrap_or(&t).trim().to_string();
            (body.contains('|') || c.to_ascii_lowercase().contains("connections")).then_some(t).filter(|t| !t.is_empty())
        })
        .collect();
    if rows.len() != npins {
        return None;
    }
    let mut roles = vec![];
    for r in &rows {
        roles.push(match r.as_str() {
            "input" | "in" | "vin" => "inp",
            "output" | "out" | "vout" => "out",
            "ground" | "gnd" => "gnd",
            "v+" | "vc+" | "vcc" | "positive power supply" | "positive supply" => "vp",
            "v-" | "vc-" | "vee" | "negative power supply" | "negative supply" => "vn",
            _ => return None,
        });
    }
    (["inp", "out"].iter().all(|x| roles.iter().filter(|r| *r == x).count() == 1) && roles.contains(&"vp") && roles.contains(&"vn")).then_some(roles)
}

/// Roles of a part whose header row lists one input and no inverting one (`* PINOUT ORDER IN COM CL OUT +V -V GAIN COMP`, `*LT1010CT PINOUT IN V+ V-
/// BIAS OUTPUT`). The current-limit sense and the gain-setting divider of a booster sit on its output (Apex PB50 / PB51 / PB58: R3 runs from GAIN
/// to the divider, so tied to the output the gain is 1 + R3 / R2); anything else stays open.
pub(super) fn buffer_row_roles(comments: &[String], npins: usize) -> Option<Vec<&'static str>> {
    for c in comments {
        let Some(at) = c.to_ascii_lowercase().find("pinout") else { continue };
        let toks: Vec<String> = c[at + 6..].split_whitespace().map(|t| t.to_ascii_lowercase()).filter(|t| !matches!(t.as_str(), "order" | "is" | "is:" | ":")).collect();
        if toks.len() != npins {
            continue;
        }
        let roles: Vec<&'static str> = toks
            .iter()
            .map(|t| match t.as_str() {
                "in" | "input" | "vin" => "inp",
                "out" | "output" | "vout" => "out",
                "gnd" | "ground" | "com" => "gnd",
                "cl" | "gain" => "fb",
                "v+" | "+v" | "vcc" => "vp",
                "v-" | "-v" | "vee" => "vn",
                _ => "x",
            })
            .collect();
        let count = |r: &str| roles.iter().filter(|x| **x == r).count();
        if count("inp") == 1 && count("out") == 1 && count("vp") == 1 && count("vn") == 1 {
            return Some(roles);
        }
    }
    None
}

/// A closed-loop buffer on its own bench (the follower test needs an inverting pin to close the loop): the output must be a straight, finite
/// multiple of the input around the bias, over the narrow sweep and over a five times wider one (which may only clip into a rail, not change the
/// slope where it is linear); gain, offset, supply current and the -3 dB frequency are what it measures. No voltage-feedback fit.
#[allow(clippy::too_many_arguments)]
pub(super) fn buffer_try(w: &mut Worker, job: &Job, lib: &Library, deck: &Deck, conv: &Converted, name: &str, roles: &[&'static str], pins: &[String], missing: Option<(String, usize, usize)>) -> Option<Outcome> {
    // a power booster does not run below ±15 V (PB50 / PB58: ±15 to ±100 V and more)
    for (vp, vn) in [(5.0, -5.0), (15.0, -15.0), (40.0, -40.0)] {
        let mut o = w.run_status(job, lib, deck, conv, &[gain_bench(roles, vp, vn, 0.0, 0.2, false)], 'X', name, missing.clone());
        let plots = w.take_plots();
        if w.dead {
            return None;
        }
        if o.status != "works" && o.status != "converted" {
            debug_log(format!("buffer {name} on {vp}/{vn}: {} {}", o.status, crate::parse::shorten(&real_error(&o.reason), 200)));
            continue;
        }
        let p = plots.as_ref().and_then(|p| p.first())?;
        let reading = gain_reading(p, vp, vn);
        debug_log(format!("buffer {name} on {vp}/{vn}: {reading:?}"));
        let Some(Reading::Linear { g, out0 }) = reading else { continue };
        if !(0.1..=100.0).contains(&g.abs()) {
            continue;
        }
        // the input does not drive the load itself: a resistor from input to output has no current gain
        let swing = |y: &[f64]| y.iter().fold((f64::MAX, f64::MIN), |(l, h), &t| (l.min(t), h.max(t)));
        let (vlo, vhi) = swing(p.get("v(bsout)")?);
        let (ilo, ihi) = swing(p.get("i(vin)")?);
        debug_log(format!("buffer {name}: gain {g:.4}, input current swing {:.3e} A, load current swing {:.3e} A", ihi - ilo, (vhi - vlo) / 10e3));
        if ihi - ilo > 0.2 * (vhi - vlo) / 10e3 {
            continue;
        }
        let (dk, mode) = if o.status == "converted" { (&conv.deck, crate::ng::Mode::Native) } else { (deck, crate::ng::Mode::Ltpsa) };
        // the wider sweep: where the output stays inside the rails, the same gain
        let wide = w.run_bench_named(dk, &gain_bench(roles, vp, vn, 0.0, 1.0, false), 'X', name, mode).ok()?;
        let (x, vo) = (&wide.x, wide.get("v(bsout)")?);
        let (a, b) = (y_at(x, vo, -0.1)?, y_at(x, vo, 0.1)?);
        if ((b - a) / 0.2 - g).abs() > 0.1 * g.abs() {
            debug_log(format!("buffer {name}: slope {:.3} on the wide sweep, {g:.3} on the narrow one", (b - a) / 0.2));
            continue;
        }
        let iq = p.get("i(vp)").and_then(|i| y_at(&p.x, i, 0.0)).map(|i| (-i - (out0 / 10e3).max(0.0)).abs());
        let mut ac = gain_bench(roles, vp, vn, 0.0, 0.2, false);
        ac.els = ac.els.into_iter().map(|e| match e {
            El::V { name, p, n, src: Src::Dc(v) } if name == "VIN" => El::V { name, p, n, src: Src::Ac(v) },
            e => e,
        }).collect();
        ac.ana = Ana::Ac { f1: 1e3, f2: 1e10, ppd: 10 };
        let f3 = w.run_bench_named(dk, &ac, 'X', name, mode).ok().and_then(|q| {
            let c = q.cget("v(bsout)")?;
            let m0 = c.first()?.0.hypot(c.first()?.1);
            let i = c.iter().position(|z| z.0.hypot(z.1) < m0 * std::f64::consts::FRAC_1_SQRT_2)?;
            q.x.get(i).copied().or_else(|| q.c.get("frequency").and_then(|f| f.get(i)).map(|z| z.0))
        });
        o.m.clear();
        o.m.insert("gain".into(), g);
        o.m.insert("gain_db".into(), 20.0 * g.abs().log10());
        o.m.insert("vs".into(), (vp - vn) / 2.0);
        o.m.insert("vos".into(), out0);
        o.m.insert("gain_amp".into(), 1.0);
        o.m.insert("buffer".into(), 1.0);
        if let Some(i) = iq {
            o.m.insert("iq".into(), i);
        }
        if let Some(f) = f3 {
            o.m.insert("f3db".into(), f);
        }
        let role_of = |r: &str| roles.iter().position(|x| *x == r).map(|i| pins[i].clone()).unwrap_or_default();
        o.fit = None;
        o.reason = format!("Closed-loop buffer, no inverting input: gain {g:.3} V/V on {vp}/{vn} V (in {}, out {}). No voltage-feedback fit.", role_of("inp"), role_of("out"));
        return Some(o);
    }
    None
}

/// The pin roles of a fully differential amplifier: both outputs and an output common-mode pin, by name (`VOUTM VOUTP VOCM VINM VINP VEE VCC PD`,
/// THS4531A; the names of an LTspice symbol), or the node names of Analog Devices' macro-models, whose header gives them as `FD output negative`,
/// `FD output positive`, `non-inverting input`, `inverting input`, supplies, `output positive`, `output negative`, `vocm input` (ADA4930, ADA4932, ADA4938,
/// ADA4939). None unless every one of these is found once: a follower cannot be closed on such a part, there is no single output.
pub(super) fn fda_roles(names: &[String]) -> Option<Vec<&'static str>> {
    let adi: Vec<String> = ["9b", "3b", "3a", "9", "99", "50", "71b", "71", "110"].iter().map(|s| s.to_string()).collect();
    if names == adi.as_slice() {
        // (the two `FD output` pins are the outputs behind a 0 V source inside the model: left open)
        return Some(vec!["x", "x", "inp", "inn", "vp", "vn", "out", "outn", "vocm"]);
    }
    let roles: Vec<&'static str> = names
        .iter()
        .map(|n| match norm(n).as_str() {
            "voutp" | "outp" | "out+" | "+out" | "vout+" | "vop" | "vo+" | "+vout" => "out",
            "voutm" | "voutn" | "vom" | "outm" | "outn" | "out-" | "-out" | "vout-" | "von" | "vo-" | "-vout" => "outn",
            "vocm" | "vcm" | "ocm" | "vo,cm" => "vocm",
            "pd" | "pdn" | "shdn" | "en" | "enable" | "shdnb" | "pdb" | "ven" => "en",
            // two pins of one supply (LMH6554)
            "vcc1" | "vcc2" => "vp",
            "vee1" | "vee2" => "vn",
            _ => name_role(n, Class::Opamp).filter(|r| matches!(*r, "inp" | "inn" | "vp" | "vn" | "gnd")).unwrap_or("x"),
        })
        .collect();
    let count = |r: &str| roles.iter().filter(|x| **x == r).count();
    (["inp", "inn", "out", "outn", "vocm"].iter().all(|r| count(r) == 1) && ["vp", "vn"].iter().all(|r| (1..=2).contains(&count(r)))).then_some(roles)
}

/// The same from the ladder in a model's header, one line for each pin in their order (THS4503: `non-inverting input`, `| inverting input` ...
/// `| | | | outputn`, `| | | | | outputp`, `| | | | | | Vocm`).
pub(super) fn fda_ladder(header: &[String], npins: usize) -> Option<Vec<&'static str>> {
    let mut roles = vec!["x"; npins];
    let mut first = None;
    let mut any = false;
    for c in header {
        let body = c.trim_start_matches('*');
        let bars = body.matches('|').count();
        let text = body.rsplit('|').next().unwrap_or("").rsplit(':').next().unwrap_or("").trim().to_ascii_lowercase();
        if bars == 0 {
            first = Some(text);
            continue;
        }
        if !any {
            any = true;
            roles[0] = first.take().map_or("x", |t| fda_label(&t));
        }
        if !text.is_empty() && bars < npins {
            roles[bars] = fda_label(&text);
        }
    }
    ["inp", "inn", "out", "outn", "vocm", "vp", "vn"].iter().all(|r| roles.iter().filter(|x| *x == r).count() == 1).then_some(roles)
}

fn fda_label(t: &str) -> &'static str {
    let has = |k: &str| t.contains(k);
    if has("vocm") || has("common mode") || has("common-mode") {
        "vocm"
    } else if has("output") {
        if has("outputn") || has("negative") || has("inverting") && !has("non") || has("output-") { "outn" } else { "out" }
    } else if has("supply") || has("power") {
        if has("negative") { "vn" } else { "vp" }
    } else if has("input") && (has("inverting") || has("positive") || has("negative")) {
        if has("non") || has("positive") { "inp" } else { "inn" }
    } else {
        "x"
    }
}

/// Fully differential amplifiers whose models and symbols number their pins (ADI ADA4930-1 / ADA4940 macro-models). The roles come from how the netlist uses
/// each pin: supplies where the Schmitt supply monitor and `BIq` sit, the power-down pin where `BIpd`/`A1` read it, the output pins at the 1 mΩ or 0 V links to the
/// output stage, the common-mode pin where the `MID` source ties it. Which input is the non-inverting one is not written anywhere: both orders are returned and
/// the bench decides (a wrong one is positive feedback and shows no difference gain of 1).
pub(super) fn fda_numbered(model: &str, npins: usize) -> Vec<Vec<&'static str>> {
    let m = model.to_ascii_lowercase();
    let (base, swap): (Vec<&'static str>, [(usize, usize); 2]) = match (m.as_str(), npins) {
        ("ada4930-1", 10) => (vec!["inp", "inn", "x", "x", "vp", "vn", "vocm", "out", "outn", "en"], [(0, 1), (7, 8)]),
        ("ada4940", 10) => (vec!["outn", "out", "inp", "inn", "vp", "vn", "x", "x", "vocm", "en"], [(2, 3), (0, 1)]),
        _ => return vec![],
    };
    let mut v = vec![base.clone()];
    for sw in [swap[0], swap[1]] {
        let mut r = base.clone();
        r.swap(sw.0, sw.1);
        v.push(r);
    }
    let mut r = base.clone();
    r.swap(swap[0].0, swap[0].1);
    r.swap(swap[1].0, swap[1].1);
    v.push(r);
    v
}

/// A fully differential amplifier in its usual circuit: 1 kΩ in, 1 kΩ of feedback from each output to the opposite input, the input swept around the
/// common-mode voltage on one side and held on it on the other, 10 kΩ from each output to the common-mode voltage. The difference of the outputs is
/// the input, by the resistors.
fn fda_bench(roles: &[&str], vp: f64, vn: f64, ana: Ana, ac: bool, internal: bool) -> Bench {
    let cm = (vp + vn) / 2.0;
    let mut els = vec![vsrc("VP", "bsvp", "0", Src::Dc(vp)), vsrc("VN", "bsvn", "0", Src::Dc(vn)), vsrc("VCM", "bscm", "0", Src::Dc(cm))];
    els.push(vsrc("VIN", "bsin", "0", if ac { Src::Ac(cm) } else { Src::Dc(cm) }));
    // (`internal`: the part holds its gain-setting resistors itself, LTC6363: the input is driven straight into its resistor pins)
    els.push(res("RG1", "bsin", "bsinp", if internal { 1e-3 } else { 1e3 }));
    els.push(res("RG2", "bscm", "bsinn", if internal { 1e-3 } else { 1e3 }));
    if !internal {
        els.push(res("RF1", "bsout", "bsinn", 1e3));
        els.push(res("RF2", "bsoutn", "bsinp", 1e3));
    }
    els.push(res("RL1", "bsout", "bscm", 10e3));
    els.push(res("RL2", "bsoutn", "bscm", 10e3));
    let mut nodes = vec![];
    for (i, r) in roles.iter().enumerate() {
        nodes.push(match *r {
            "inp" => "bsinp".to_string(),
            "inn" => "bsinn".to_string(),
            "out" => "bsout".to_string(),
            "outn" => "bsoutn".to_string(),
            "vocm" => "bscm".to_string(),
            "vp" | "en" => "bsvp".to_string(),
            "vn" => "bsvn".to_string(),
            "gnd" => "0".to_string(),
            _ => {
                let n = format!("bsx{i}");
                els.push(res(&format!("RX{i}"), &n, "0", 1e6));
                n
            }
        });
    }
    els.push(El::Dut { nodes });
    Bench { name: "fda".into(), els, ana, reltol: 1e-4 }
}

/// What the sweep of [`fda_bench`] shows: (difference gain, offset of the difference, output common mode against `cm`), when the two outputs move
/// in a straight line, opposite and about equal, inside the rails.
pub(super) fn fda_reading(p: &Plot, vp: f64, vn: f64, gt: f64) -> Option<(f64, f64, f64)> {
    let (a, b) = (p.get("v(bsout)")?, p.get("v(bsoutn)")?);
    let n = p.x.len().min(a.len()).min(b.len());
    if n < 5 {
        return None;
    }
    let cm = (vp + vn) / 2.0;
    let slope = |y: &[f64]| (y[n - 1] - y[0]) / (p.x[n - 1] - p.x[0]);
    let (sa, sb) = (slope(a), slope(b));
    let d: Vec<f64> = (0..n).map(|i| a[i] - b[i]).collect();
    let g = slope(&d);
    let mid = n / 2;
    // each output carries half of it, in opposite senses; the difference is straight; nothing on a rail
    let line = |i: usize| d[0] + g * (p.x[i] - p.x[0]);
    let straight = (0..n).all(|i| (d[i] - line(i)).abs() <= 0.03 * (g * (p.x[n - 1] - p.x[0])).abs() + 1e-3);
    let inside = a.iter().chain(b.iter()).all(|v| v.is_finite() && *v < vp - 0.05 && *v > vn + 0.05);
    let ocm = (a[mid] + b[mid]) / 2.0 - cm;
    ((0.8 * gt..=1.2 * gt).contains(&g) && sa * sb < 0.0 && (sa.abs() - sb.abs()).abs() < 0.3 * g && straight && inside && ocm.abs() < 0.3).then_some((g, d[mid], ocm))
}

/// A fully differential amplifier on its own bench: it must keep the difference of its outputs at the input, with the two outputs moving in opposite
/// senses around the common-mode pin's voltage. No follower numbers, no voltage-feedback fit.
#[allow(clippy::too_many_arguments)]
pub(super) fn fda_try(w: &mut Worker, job: &Job, lib: &Library, deck: &Deck, conv: &Converted, name: &str, roles: &[&'static str], missing: Option<(String, usize, usize)>) -> Option<Outcome> {
    // LTC6363-.5 / -1 / -2 hold their gain-setting resistors (gain 0.5, 1, 2 from the name): the input is driven straight into them
    let internal_gain = name.to_ascii_lowercase().strip_prefix("ltc6363-").and_then(|g| g.parse::<f64>().ok());
    let mut modes: Vec<(bool, f64)> = vec![(false, 1.0)];
    modes.extend(internal_gain.map(|g| (true, g)));
    let tries: Vec<(f64, f64, bool, f64)> = modes.iter().flat_map(|&(i, gt)| [(5.0, -5.0), (2.5, -2.5), (5.0, 0.0)].map(|(vp, vn)| (vp, vn, i, gt))).collect();
    for (vp, vn, internal, gt) in tries {
        let cm = (vp + vn) / 2.0;
        let sweep = Ana::Dc { src: "VIN".into(), start: cm - 0.5, stop: cm + 0.5, step: 0.125 };
        let mut o = w.run_status(job, lib, deck, conv, &[fda_bench(roles, vp, vn, sweep, false, internal)], 'X', name, missing.clone());
        let plots = w.take_plots();
        if w.dead {
            return None;
        }
        if o.status != "works" && o.status != "converted" {
            debug_log(format!("fda {name} on {vp}/{vn}: {} {}", o.status, crate::parse::shorten(&real_error(&o.reason), 200)));
            continue;
        }
        let p = plots.as_ref().and_then(|p| p.first())?;
        let Some((g, vod, ocm)) = fda_reading(p, vp, vn, gt) else {
            debug_log(format!("fda {name} on {vp}/{vn}: no differential gain of {gt} (out+ {:?}, out- {:?})", p.get("v(bsout)").map(|v| [v[0], v[v.len() - 1]]), p.get("v(bsoutn)").map(|v| [v[0], v[v.len() - 1]])));
            continue;
        };
        let iq = p.get("i(vp)").and_then(|i| y_at(&p.x, i, cm)).map(f64::abs);
        let (dk, mode) = if o.status == "converted" { (&conv.deck, crate::ng::Mode::Native) } else { (deck, crate::ng::Mode::Ltpsa) };
        let f3 = w.run_bench_named(dk, &fda_bench(roles, vp, vn, Ana::Ac { f1: 1e3, f2: 1e10, ppd: 10 }, true, internal), 'X', name, mode).ok().and_then(|q| {
            let (a, b) = (q.cget("v(bsout)")?, q.cget("v(bsoutn)")?);
            let m: Vec<f64> = a.iter().zip(b).map(|(x, y)| (x.0 - y.0).hypot(x.1 - y.1)).collect();
            let i = m.iter().position(|v| *v < m[0] * std::f64::consts::FRAC_1_SQRT_2)?;
            q.x.get(i).copied()
        });
        o.m.clear();
        o.m.insert("gain".into(), g);
        o.m.insert("vs".into(), (vp - vn) / 2.0);
        o.m.insert("vos".into(), vod);
        o.m.insert("vocm_err".into(), ocm);
        o.m.insert("gain_amp".into(), 1.0);
        o.m.insert("fda".into(), 1.0);
        if let Some(i) = iq {
            o.m.insert("iq".into(), i);
        }
        if let Some(f) = f3 {
            o.m.insert("f3db".into(), f);
        }
        o.fit = None;
        o.reason = format!("Fully differential amplifier: output difference {g:.3} x input {} on {vp}/{vn} V. No voltage-feedback fit.", if internal { "(its own gain-setting resistors)" } else { "with 1 k input and feedback resistors" });
        return Some(o);
    }
    None
}

/// Class check of a follower that passed: the gain from the inverting input must be about equal and opposite to the gain from the
/// non-inverting one (open loop, 1 Hz). `None`: the bench did not run (no verdict). `Some((ap, an))`: magnitudes in V/V and whether
/// the pair is differential.
pub(super) fn differential_pair(w: &mut Worker, deck: &Deck, mode: crate::ng::Mode, name: &str, roles: &[&'static str], vp: f64, vn: f64, cm: f64) -> Option<(f64, f64, bool)> {
    let mut bp = opamp_benches_cm(roles, vp, vn, 1e-3, 0.5, 0.0, cm, 20).remove(1);
    bp.ana = Ana::Ac { f1: 1.0, f2: 10.0, ppd: 1 };
    let bn = openloop_inn_bench(roles, vp, vn, cm);
    let p = w.run_bench_named(deck, &bp, 'X', name, mode).ok()?;
    let q = w.run_bench_named(deck, &bn, 'X', name, mode).ok()?;
    let a = *p.cget("v(bsout)")?.first()?;
    let b = *q.cget("v(bsout)")?.first()?;
    let (ma, mb) = (a.0.hypot(a.1), b.0.hypot(b.1));
    if !(ma.is_finite() && mb.is_finite()) || ma <= 0.0 || mb <= 0.0 {
        return Some((ma, mb, false));
    }
    // ratio b / a: magnitude within a factor 3, angle within 60 degrees of 180
    let (re, im) = ((a.0 * b.0 + a.1 * b.1) / (ma * ma), (a.0 * b.1 - a.1 * b.0) / (ma * ma));
    let ratio = mb / ma;
    let ang = im.atan2(re).to_degrees().abs();
    Some((ma, mb, (0.33..=3.0).contains(&ratio) && (120.0..=180.0).contains(&ang)))
}

/// `opamp` or `comparator` for an amplifier the catalog files as `other`, by its series: instrumentation, current-sense,
/// difference and differential amplifiers, buffers, and op-amps of series the catalog's rules do not know. None for
/// multipliers, switches, and amplifiers with a comparator on the chip (INA301, LT6108, MAX4373): their second output would
/// stay open in a gain stage.
pub fn series_kind(mpn: &str) -> Option<&'static str> {
    let up = mpn.to_ascii_uppercase();
    let letters: String = up.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    let digits: String = up[letters.len()..].chars().take_while(|c| c.is_ascii_digit()).collect();
    let n: u32 = digits.parse().ok()?;
    if up.starts_with("TS3V") {
        return Some("comparator");
    }
    let of = |r: &[std::ops::RangeInclusive<u32>]| r.iter().any(|r| r.contains(&n));
    let amp = match letters.as_str() {
        "INA" => !of(&[200..=209, 300..=303, 381..=381]),
        "AD" => of(&[620..=629, 8129..=8145, 8202..=8237, 8250..=8253, 8410..=8429, 8475..=8479]),
        "ADA" => of(&[4830..=4830, 4922..=4960]),
        "AMP" | "BUF" | "OPA" | "THS" | "TSH" | "LMH" | "TEB" | "NCS" if !of(&[2200..=2203]) => true,
        "LT" => of(&[1101..=1102, 1166..=1168, 1990..=1997, 5400..=5401, 6013..=6014, 6100..=6107, 6375..=6376, 6402..=6402, 6410..=6411, 6552..=6559]),
        "LTC" => of(&[6101..=6106, 6362..=6363, 6373..=6373, 6400..=6420]),
        "MAX" => of(&[435..=436, 4069..=4081, 4090..=4090, 4147..=4147, 4173..=4173, 4194..=4205, 4294..=4294, 4372..=4372, 4383..=4386, 4418..=4419, 4460..=4462, 4487..=4487, 44281..=44281]),
        "PGA" => of(&[848..=870]),
        "LS" => of(&[204..=204, 404..=404]),
        "MC" => of(&[3403..=3403, 4558..=4558]),
        "TDA" => of(&[2320..=2320, 7910..=7910]),
        "TDB" => n == 7910,
        "TS" => of(&[512..=514]),
        "MCP" => of(&[6001..=6009]),
        "TLC" => n == 271,
        _ => false,
    };
    if amp {
        return Some("opamp");
    }
    let comp = match letters.as_str() {
        "TS" => of(&[372..=374, 3702..=3704]),
        "TSX" => of(&[370..=370, 3702..=3704]),
        "NCS" => of(&[2200..=2203]),
        "LM" => n == 139,
        "LMC" => n == 6953,
        "MCP" => n == 65 && up.starts_with("MCP65R4"),
        "TLV" => n == 9022,
        "MAX" => n == 40025,
        _ => false,
    };
    comp.then_some("comparator")
}

/// An instrumentation, difference or current-sense amplifier by its series: never a unity-gain follower, so the op-amp
/// benches have nothing to read. AMP04 and INA326 give no gain at all without their resistor, and the follower search
/// waits out every supply on them.
pub fn is_gain_series(mpn: &str) -> bool {
    let up = mpn.to_ascii_uppercase();
    let letters: String = up.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    let digits: String = up[letters.len()..].chars().take_while(|c| c.is_ascii_digit()).collect();
    let Ok(n) = digits.parse::<u32>() else { return false };
    let of = |r: &[std::ops::RangeInclusive<u32>]| r.iter().any(|r| r.contains(&n));
    match letters.as_str() {
        "INA" => n != 1620,
        "AD" => of(&[620..=629, 8202..=8237, 8250..=8253, 8410..=8429, 8475..=8479]),
        "AMP" => of(&[1..=4]),
        "LT" => of(&[1101..=1102, 1167..=1168, 6100..=6107, 6370..=6370]),
        "LTC" => of(&[2053..=2053, 6101..=6106]),
        "MAX" => of(&[4069..=4081, 4173..=4173, 4194..=4199, 4372..=4372, 4460..=4462]),
        "NCS" => of(&[210..=214]),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gain_series_are_no_followers() {
        assert!(["INA326", "AMP04E_AD", "AD624A_AD", "MAX4372F", "LTC6101"].iter().all(|m| is_gain_series(m)));
        assert!(["INA1620", "AD8602/AD", "OPA141", "LT1994", "MAX4200_MX", "AMPX"].iter().all(|m| !is_gain_series(m)));
    }

    #[test]
    fn amplifiers_filed_as_other_are_measured_as_amplifiers() {
        for m in ["INA180A1", "INA128/BB", "AD620S/AD", "BUF634_AB", "LTC6400-20", "MAX4372F", "THS4521", "TSH22", "LMH6551", "TS514", "NCS210R"] {
            assert_eq!(series_kind(m), Some("opamp"), "{m}");
        }
        for m in ["TS3702S", "TS3V3704", "NCS2202", "LM139ATC", "MCP65R41_1202"] {
            assert_eq!(series_kind(m), Some("comparator"), "{m}");
        }
        for m in ["AD633J", "AD630K", "MAX4541", "MAX4684", "INA301A1", "LT6108-1", "MAX4373F", "TLC226A", "PGA900_DAC_OUT", "SN74HC74", "INA"] {
            assert_eq!(series_kind(m), None, "{m}");
        }
    }

    fn plot(x: Vec<f64>, vo: Vec<f64>) -> Plot {
        let mut p = Plot::default();
        p.x = x;
        p.v.insert("v(bsout)".into(), vo);
        p
    }

    fn sweep(cm: f64, vd: f64) -> Vec<f64> {
        (0..9).map(|k| cm - vd + vd * k as f64 / 4.0).collect()
    }

    #[test]
    fn a_fully_differential_amplifier_needs_both_outputs_and_a_common_mode_pin() {
        let c = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(fda_roles(&c(&["VOUTM", "VOUTP", "VOCM", "VINM", "VINP", "VEE", "VCC", "PD"])), Some(vec!["outn", "out", "vocm", "inn", "inp", "vn", "vp", "en"]));
        assert_eq!(fda_roles(&c(&["9b", "3b", "3a", "9", "99", "50", "71b", "71", "110"])).unwrap()[8], "vocm");
        assert_eq!(fda_roles(&c(&["IN+", "IN-", "V+", "V-", "OUT"])), None);
        assert_eq!(fda_roles(&c(&["IN+", "IN-", "V+", "V-", "OUT+", "OUT-"])), None);
    }

    #[test]
    fn the_reading_of_a_fully_differential_amplifier_wants_opposite_outputs() {
        let x: Vec<f64> = (0..9).map(|k| -0.5 + k as f64 * 0.125).collect();
        let mut p = Plot::default();
        p.x = x.clone();
        p.v.insert("v(bsout)".into(), x.iter().map(|v| 0.5 * v).collect());
        p.v.insert("v(bsoutn)".into(), x.iter().map(|v| -0.5 * v).collect());
        let (g, _, ocm) = fda_reading(&p, 5.0, -5.0, 1.0).unwrap();
        assert!((g - 1.0).abs() < 1e-9 && ocm.abs() < 1e-9);
        // one output moving, the other stuck: a single-ended stage, not this
        p.v.insert("v(bsoutn)".into(), vec![0.0; 9]);
        p.v.insert("v(bsout)".into(), x.clone());
        assert!(fda_reading(&p, 5.0, -5.0, 1.0).is_none());
    }

    #[test]
    fn a_buffer_is_known_by_its_ladder() {
        let c = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let el = c(&["* CONNECTIONS INPUT", "*              |  V+", "*              |  |  VC+ ", "*              |  |  |  V-", "*              |  |  |  |  VC-", "*              |  |  |  |  |  OUTPUT", "*              |  |  |  |  |    |"]);
        assert_eq!(buffer_roles(&el, 6), Some(vec!["inp", "vp", "vp", "vn", "vn", "out"]));
        let mx = c(&["* connections:      input", "*                   |   ground", "*                   |   |     positive power supply", "*                   |   |     |   negative power supply", "*                   |   |     |   |   output", "*                   |   |     |   |   |"]);
        assert_eq!(buffer_roles(&mx, 5), Some(vec!["inp", "gnd", "vp", "vn", "out"]));
        // an amplifier with both inputs is no buffer
        let oa = c(&["* CONNECTIONS:   NON-INVERTING INPUT", "*                | INVERTING INPUT", "*                | | POSITIVE POWER SUPPLY", "*                | | | NEGATIVE POWER SUPPLY", "*                | | | | OUTPUT"]);
        assert_eq!(buffer_roles(&oa, 5), None);
        // nor is a row count that does not match the pins
        assert_eq!(buffer_roles(&mx, 6), None);
    }

    #[test]
    fn the_transient_reading_averages_the_end_of_each_input_level() {
        // 0.1 V on the first level, 0.3 V on the second, with a ripple a chopper would leave; the start of each level (settling) is not read
        let x: Vec<f64> = (0..=1600).map(|k| k as f64 * 1e-5).collect();
        let vo: Vec<f64> = x.iter().map(|&t| {
            let level = if t < TRAN_T { 0.1 * (1.0 - (-t / 1e-3).exp()) } else { 0.1 + 0.2 * (1.0 - (-(t - TRAN_T) / 1e-3).exp()) };
            level + 0.002 * (t * 2.0 * std::f64::consts::PI / 330e-6).sin()
        }).collect();
        match gain_reading_tran(&plot(x, vo), 5.0, -5.0, 0.1) {
            Some((Reading::Linear { g, out0 }, _)) => {
                assert!((g - 1.0).abs() < 0.03, "{g}");
                assert!((out0 - 0.2).abs() < 0.01, "{out0}");
            }
            r => panic!("{r:?}"),
        }
        // too short a run (the second level was not reached) is no reading
        let x: Vec<f64> = (0..=500).map(|k| k as f64 * 1e-5).collect();
        let vo = vec![0.1; x.len()];
        assert!(gain_reading_tran(&plot(x, vo), 5.0, -5.0, 0.1).is_none());
    }

    #[test]
    fn a_note_for_transient_analysis_only_is_found() {
        let c = |s: &str| vec![s.to_string()];
        assert!(tran_only_text(&c("* Note: This model should be used for TRAN analysis only! Do not use for AC or NOISE analysis.")));
        assert!(!tran_only_text(&c("* Pinout: IN+ IN- VCC VEE OUT")));
    }

    #[test]
    fn reads_a_straight_line_as_gain() {
        let x = sweep(0.0, 0.02);
        let vo = x.iter().map(|v| 0.01 + 10.0 * v).collect();
        match gain_reading(&plot(x, vo), 5.0, -5.0) {
            Some(Reading::Linear { g, out0 }) => {
                assert!((g - 10.0).abs() < 1e-6, "{g}");
                assert!((out0 - 0.01).abs() < 1e-6);
            }
            r => panic!("{r:?}"),
        }
    }

    #[test]
    fn a_flat_output_is_no_gain_and_a_clipped_one_is_nonlinear() {
        let x = sweep(0.0, 0.2);
        assert_eq!(gain_reading(&plot(x.clone(), vec![0.1; 9]), 5.0, -5.0), Some(Reading::Flat));
        // gain 100 over ±0.2 V: the output sits on the rails
        let vo = x.iter().map(|v| (100.0 * v).clamp(-4.99, 4.99)).collect();
        assert_eq!(gain_reading(&plot(x.clone(), vo), 5.0, -5.0), Some(Reading::Nonlinear));
        // gain 1000 at a rail-to-rail output: the output holds the rail over the whole sweep, which is no insensitivity
        assert_eq!(gain_reading(&plot(x.clone(), vec![4.99; 9]), 5.0, -5.0), Some(Reading::Nonlinear));
        // a bend inside the rails
        let vo = x.iter().map(|v| 3.0 * v * v.abs() / 0.2).collect();
        assert_eq!(gain_reading(&plot(x, vo), 5.0, -5.0), Some(Reading::Nonlinear));
    }

    #[test]
    fn an_inverting_gain_has_a_negative_slope() {
        let x = sweep(0.0, 0.2);
        let vo = x.iter().map(|v| 1.0 - 0.5 * v).collect();
        assert!(matches!(gain_reading(&plot(x, vo), 5.0, -5.0), Some(Reading::Linear { g, .. }) if (g + 0.5).abs() < 1e-9));
    }

    #[test]
    fn the_gain_bench_ties_reference_pins_and_drives_one_input() {
        let roles = ["inp", "inn", "vp", "vn", "out", "x"];
        let b = gain_bench(&roles, 5.0, -5.0, 0.0, 0.02, false);
        let text = b.spice_lines('X', "dut").join("\n");
        assert!(text.contains("RX5 bsx5 0"), "{text}");
        assert!(!text.contains("bsref"));
        assert!(text.contains(".dc VIN"), "{text}");
        let roles = ["inp", "inn", "vp", "vn", "out", "ref", "fb"];
        let t = gain_bench(&roles, 5.0, -5.0, 0.0, 0.02, true).spice_lines('X', "dut").join("\n");
        assert!(t.contains("VREF bsref 0"), "{t}");
        // the swept source is on the inverting input
        assert!(t.contains("VIN bsinn 0") && t.contains("VCM bsinp 0"), "{t}");
    }

    #[test]
    fn a_half_scale_copy_is_a_gain_of_one_closed_on_itself() {
        let x: Vec<f64> = vec![-0.5, 0.0, 0.5];
        let half = plot(x.clone(), x.iter().map(|v| 0.5 * v).collect());
        assert!(scaled_copy(&half, 0.0, 5.0));
        // a unity follower, a flat output and a bent one are not
        assert!(!scaled_copy(&plot(x.clone(), x.clone()), 0.0, 5.0));
        assert!(!scaled_copy(&plot(x.clone(), vec![2.0; 3]), 0.0, 5.0));
        assert!(!scaled_copy(&plot(x, vec![0.0, 0.0, 0.5]), 0.0, 5.0));
    }

    #[test]
    fn tie_variants_try_open_first_and_cap_at_three_pins() {
        let roles = ["inp", "inn", "vp", "vn", "out", "x", "x", "x", "x"];
        let v = tie_variants(&roles, &[5, 6, 7, 8]);
        assert_eq!(v.len(), 27);
        assert_eq!(v[0], roles.to_vec());
        // fewest changes first; the fourth pin never changes
        assert_eq!(v[1].iter().filter(|r| matches!(**r, "ref" | "fb")).count(), 1);
        assert!(v.iter().all(|r| r[8] == "x"));
        assert!(v.iter().any(|r| r[5] == "fb" && r[6] == "ref"));
    }

    #[test]
    fn outcome_names_the_gain_and_the_pins() {
        let h = GainHit { roles: vec!["inp", "inn", "vp", "vn", "out"], vp: 5.0, vn: -5.0, cm: 0.0, vd: 0.02, gp: 10.0, gn: -10.0, out0: 0.01, iq: Some(1e-3) };
        let pins: Vec<String> = ["IN+", "IN-", "VCC", "VEE", "OUT"].iter().map(|s| s.to_string()).collect();
        let o = gain_outcome(Outcome { status: "works".into(), ..Default::default() }, &h, &pins);
        assert_eq!(o.status, "works");
        assert!(o.reason.contains("gain 10.000 V/V (20.0 dB)") && o.reason.contains("+in IN+"), "{}", o.reason);
        assert_eq!(o.m.get("gain_amp"), Some(&1.0));
        assert!(o.fit.is_none());
    }
}
