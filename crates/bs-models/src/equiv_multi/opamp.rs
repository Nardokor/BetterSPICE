//! Op-amps and comparators (`opamp`): the live-view family for the `opamp` and `comparator` subcircuits that the
//! device-class fit (`ic.rs`) does not fit.
//!
//! `ic.rs` fits the voltage-feedback op-amps that the follower and open-loop benches can read. The parts left without
//! a fit are read here:
//!
//! - an **externally compensated** op-amp (LM101A / LM108 / LM301A / LM308 / NE5534 and the like): its compensation
//!   pins are open in the device-class benches, so the open-loop gain has no dominant pole and no crossing. The header
//!   names the compensation pins and often the capacitor (`NODES 1 AND 8 = COMPENSATION PINS`, `USE C=30 PF`); the
//!   family puts a capacitor between them (or from the one pin to ground), taking the header's value first and then
//!   the smallest standard value (30 pF, 100 pF, 300 pF, 1 nF, 3 nF, 10 nF) that gives an open-loop crossing with at
//!   least 10 degrees of phase margin. The fit uses that compensated vendor model; the live part is an internally
//!   compensated op-amp with the same GBW, phase margin and slew, and the compensation pins stay open.
//! - a **current-feedback** amplifier (follows only with a resistor in the feedback path, e.g. AD8001 / LMH6702) or a
//!   **closed-loop buffer** (one input, no inverting pin, e.g. EL2005 / MAX497 / LT1010): there is no voltage-feedback
//!   open-loop crossing to read. The family fits a voltage-feedback stand-in to the follower response instead: the
//!   loop crossover, the frequency where Re(H) = 0.5 (|T| = 1 for T = H / (1 - H) of the measured H(jw) = Vout / Vin),
//!   is the GBW target (limit 10 %) and the phase margin there (180 deg + arg T, limit 10 deg) is the PM target; plus
//!   offset, bias current, output swing, supply current, PSRR and output current. The engine's follower loop gain is
//!   its open-loop gain, so the fit core tunes the engine's crossing and margin to those targets. For a closed-loop
//!   buffer the inverting pin of the engine op-amp is mapped onto the output pin, so the live part is a follower.
//! - a **comparator** that switches cleanly at its reference on a 10 kOhm pull-up at one of the five supplies the
//!   device-class benches use (5 V, +-5 V, 12 V, 3.3 V, 1.8 V): threshold (`vos`), output low level (`rout`), supply
//!   current, delay (`tpd`) and the open-drain output (`opendrain`, from a pull-up 2 V above V+) are fitted. Limits:
//!   delay 25 %, output levels 5 % of the supply, and the existing threshold gate (100 mV).
//!
//! Limits (in `ic.rs`): open-loop gain 3 dB, GBW 10 %, phase margin 10 deg, slew 15 %, supply current 20 %, offset
//! 0.5 mV, CMRR and PSRR 6 dB at 1 kHz; output swing 100 mV or 5 % of the supply; comparator delay 25 %, output levels
//! 5 %. Bias current and output current are fitted and reported in the record sentence; no limit is set for them.
//!
//! The record: `equiv = {type: "opamp"|"comparator", variant?, p, pins}` (engine pin order in+, in-, out, v+, v-);
//! `err` = the worst error divided by its limit (1.0 = at the limit), `limit` = 1.0, `over_limit` = `err > 1.0`; `max`
//! is the largest relative measurement error; `how` lists the measured figures and the worst limit. The generic run
//! keeps an over-limit record as its flagged best candidate; `models equiv --family multi` ignores it, as before.
//!
//! Parts that are none of these (an instrumentation amplifier, a fixed-gain or fully differential amplifier, a
//! multiplier / VGA / log amplifier) do not follow as a unity-gain buffer in any pin order; the family returns
//! `Ok(None)` with the reason, and the N-port fallback of `equiv_multi.rs` keeps the pins from floating.

use crate::bench::{Ana, Bench, Class, El, Src};
use crate::equiv::{EquivJob, EquivOut};
use crate::ic;
use crate::ng::{NgFail, Plot};
use serde_json::json;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use super::family::Family;
use super::HowText;
use super::PinRig;

/// Supplies the follower search tries, in order (the device-class benches' order: +-5, +-15, +-2.5, single 5,
/// +-40 V).
const SUPPLIES: [(f64, f64); 5] = [(5.0, -5.0), (15.0, -15.0), (2.5, -2.5), (5.0, 0.0), (40.0, -40.0)];
/// Supplies the comparator search tries, in order (the device-class benches' order).
const COMP_SUPPLIES: [(f64, f64); 5] = [(5.0, 0.0), (5.0, -5.0), (12.0, 0.0), (3.3, 0.0), (1.8, 0.0)];
/// Standard compensation capacitors tried after the value the header names (F), smallest first.
const COMP_CAPS: [f64; 6] = [30e-12, 100e-12, 300e-12, 1e-9, 3e-9, 10e-9];

pub struct OpampFamily;

impl Family for OpampFamily {
    fn name(&self) -> &'static str {
        "opamp"
    }

    fn applies(&self, job: &EquivJob, _pins: &[String]) -> bool {
        (matches!(job.kind.as_str(), "opamp" | "comparator") || matches!(job.mode.as_str(), "opamp" | "comparator")) && !ic::gain::is_gain_series(&job.mpn)
    }

    fn fit(&self, job: &EquivJob, rig: &mut PinRig, pins: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
        let comparator = job.kind == "comparator" || job.mode == "comparator";
        if pins.len() < 3 {
            *why = Some("opamp-pins: fewer than 3 pins".into());
            return Ok(None);
        }
        let r = if comparator {
            fit_comparator(job, rig, pins, why)
        } else {
            fit_opamp(job, rig, pins, why).map(|o| match two_channels(pins) {
                Some((_, second)) => o.map(|o| both_channels(o, &second)),
                None => o,
            })
        };
        match r {
            // a bench that timed out or killed ngspice: this family cannot take the part, so it returns `Ok(None)`
            // and the next family (the vendor's own network) gets its turn; an error here would end the whole
            // families stage and lose the network fit after it (LT1882, LMH6552, OPA818)
            Err(e) if e.fatal || e.kind == "timeout" => {
                let msg: String = e.message.chars().take(140).collect();
                *why = Some(format!("opamp-bench: {msg}; no op-amp stand-in"));
                Ok(None)
            }
            other => other,
        }
    }

    /// The vendor's own network is exact: when it fits the model too, take it instead of the fitted stand-in.
    fn yields_to_network(&self) -> bool {
        true
    }
}

// ------------------------------------------------------------------------------------------------------ helpers

pub(super) fn sig(x: f64) -> f64 {
    if !x.is_finite() || x == 0.0 {
        return x;
    }
    format!("{x:.3e}").parse().unwrap_or(x)
}

pub(super) fn fmt_si(x: f64, unit: &str) -> String {
    if x == 0.0 || !x.is_finite() {
        return format!("{x} {unit}");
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
    format!("{s} {}{}", pre[(e + 5) as usize], unit)
}

pub(super) fn worst_key(n: &BTreeMap<String, f64>) -> (String, f64) {
    n.iter().max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal)).map(|(k, v)| (k.clone(), *v)).unwrap_or_default()
}

// -------------------------------------------------------------------------------------------------------- text

/// One key figure of a fit without its parenthetical or filler: `loop crossover 14.6 MHz (GBW limit)` becomes
/// `loop crossover 14.6 MHz`, `Iq 5.52 mA` becomes `supply current 5.52 mA`. Items that say nothing (`not
/// measured`, `push-pull output`) are left out.
fn clean_figure(s: &str) -> Option<String> {
    let mut t = String::new();
    let mut depth = 0usize;
    for c in s.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ if depth == 0 => t.push(c),
            _ => {}
        }
    }
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    let t = t.trim_end_matches(" there").trim().to_string();
    let low = t.to_ascii_lowercase();
    if t.is_empty() || !t.chars().any(|c| c.is_ascii_digit()) || low.contains("not measured") || t.ends_with('?') {
        return None;
    }
    let t = t.replace('µ', "u").replace('Ω', "ohm");
    let named = [
        ("Iq ", "supply current "),
        ("Vos ", "offset "),
        ("Ib ", "input bias current "),
        ("PM ", "phase margin "),
        ("Aol ", "open-loop gain "),
        ("Isc ", "output current "),
    ];
    let t = named.iter().find_map(|(from, to)| t.strip_prefix(from).map(|rest| format!("{to}{rest}"))).unwrap_or(t);
    Some(t)
}

/// The source phrase and key figures of a fit sentence, or None for a text that is not a fit sentence.
fn fit_parts(long: &str) -> Option<(&'static str, Vec<String>)> {
    let body = long.split("; worst error").next().unwrap_or(long);
    let (source, rest) = if let Some(r) = body.strip_prefix("op-amp: ") {
        ("Measured on the vendor model", r.split("; fitted to").next().unwrap_or(r))
    } else if let Some(r) = body.strip_prefix("op-amp stand-in for a ") {
        let after = r.split_once("fitted to the follower response").map(|(_, x)| x)?;
        let after = match after.strip_prefix(" (read with Rf") {
            Some(x) => x.split_once(')').map(|(_, y)| y).unwrap_or(x),
            None => after,
        };
        ("Fitted to the follower response", after.strip_prefix(": ").unwrap_or(after))
    } else if let Some(r) = body.strip_prefix("comparator: ") {
        ("Measured on the vendor model", r.split("; fitted to").next().unwrap_or(r))
    } else {
        return None;
    };
    let figures: Vec<String> = rest
        .split([',', ';'])
        .filter_map(clean_figure)
        .filter(|f| !f.starts_with("open-loop sweep") && !f.starts_with("externally compensated"))
        .collect();
    Some((source, figures))
}

/// The short user text and the long text of one fit: the long sentence is `detail`; `how` is its source and key
/// figures through the shared text helper (at most 240 characters; figures that do not fit stay in `detail`).
fn fit_text(long: String) -> (String, String) {
    let Some((source, figures)) = fit_parts(&long) else { return (long.clone(), long) };
    let mut t = HowText::new(source);
    for f in figures {
        t.figure(f);
    }
    (t.how(), long)
}

// ------------------------------------------------------------------------------------------------------ class

/// The headline figures of a fit against the part class: an amplifier runs up to 10 GHz (a decompensated
/// voltage-feedback one has a product of 3 to 4 GHz: MAX4305, OPA847); the slew is above 1 V/ms and the offset under 50 mV. A reading
/// outside the class is a wrong pin map, not a fit: the family returns none with the reason.
fn class_violation(gbw: f64, slew: Option<f64>, vos: Option<f64>) -> Option<String> {
    let max_gbw = 10e9;
    let mut bad: Vec<String> = vec![];
    if !(gbw.is_finite() && gbw > 0.0 && gbw <= max_gbw) {
        bad.push(format!("GBW {}", fmt_si(gbw, "Hz")));
    }
    if let Some(s) = slew.filter(|s| s.is_finite()) {
        if s <= 1e3 {
            bad.push(format!("slew {}", fmt_si(s, "V/s")));
        }
    }
    if let Some(v) = vos.filter(|v| v.is_finite()) {
        if v.abs() >= 50e-3 {
            bad.push(format!("offset {}", fmt_si(v, "V")));
        }
    }
    (!bad.is_empty()).then(|| format!("opamp-class: figures outside the part class ({}); no op-amp stand-in", bad.join(", ")))
}

/// True when the fit's pin order agrees with the roles the header states: every pin the header names as one of
/// the five core roles must carry that role in the fit; pins the header leaves open may be used.
pub(super) fn roles_agree(stated: &[&str], used: &[&str]) -> bool {
    stated.iter().enumerate().all(|(i, s)| {
        if matches!(*s, "inp" | "inn" | "vp" | "vn" | "out") {
            used.get(i) == Some(s)
        } else {
            true
        }
    })
}

/// The fit's pin order against the roles the header states: when the header names the pins (a bar ladder, explicit
/// pin designations) and the follower was found on a different order, the pins were not recognised: none, not a
/// fit on a guessed pin map.
fn pins_recognised(header: &[String], pins: &[String], used: &[&str], why: &mut Option<String>) -> bool {
    let Some(stated) = ic::stated_pin_roles(header, pins, Class::Opamp) else { return true };
    if roles_agree(&stated, used) {
        return true;
    }
    *why = Some(format!(
        "opamp-pins: pins not recognised: the header names the pin roles as {:?}, the follower used {:?}; no op-amp stand-in",
        stated, used
    ));
    false
}

/// The DUT node list of a follower bench in the order of the subckt pins `roles` (the same map as `ic`'s follower
/// bench: in+ to the input, in- (with a feedback resistor) to the feedback node, out to the output, supplies to
/// their nodes, gain / current-limit pins on the output, unknown pins on 1 MOhm to ground).
fn follower_nodes(roles: &[&str], rf: f64) -> (Vec<String>, Vec<El>) {
    let mut nodes = vec![];
    let mut extra = vec![];
    for (i, r) in roles.iter().enumerate() {
        let n = match *r {
            "inp" => "bsinp".to_string(),
            "inn" if rf > 0.0 => "bsfb".to_string(),
            "inn" | "out" | "fb" => "bsout".to_string(),
            "vp" | "en" => "bsvp".to_string(),
            "vn" => "bsvn".to_string(),
            "gnd" => "0".to_string(),
            _ => {
                let n = format!("bsx{i}");
                extra.push(El::R { name: format!("RX{i}"), a: n.clone(), b: "0".into(), r: 1e6 });
                n
            }
        };
        nodes.push(n);
    }
    (nodes, extra)
}

/// Bench roles for a pin-role list: a gain / current-limit pin (`fb`) of a booster is tied to the output, as the
/// vendor's own booster bench does; all other roles pass through.
fn bench_roles(roles: &[&'static str]) -> Vec<&'static str> {
    roles.iter().map(|r| if *r == "fb" { "out" } else { *r }).collect()
}

/// Engine pin map (engine pins in+, in-, out, v+, v- -> subckt pin index): a part with no inverting pin (a closed-loop
/// buffer) closes the engine op-amp on itself (in- on the output pin).
fn engine_pinmap(roles: &[&str]) -> Option<Vec<usize>> {
    let g = |r: &str| roles.iter().position(|x| *x == r);
    Some(vec![g("inp")?, g("inn").or_else(|| g("out"))?, g("out")?, g("vp")?, g("vn")?])
}

/// The compensation network a header names: `NODES 1 AND 8 = COMPENSATION PINS` (pin names on a line that says
/// compensation), else the pins the core roles leave open when the header says compensation (`compensation` in a
/// ladder). Two pins: a capacitor between them; one pin: to ground. Value from `C=30 PF` / `C = 100 pF`, else default
/// 30 pF. None when the header names no compensation.
#[derive(Clone, Debug)]
struct Comp {
    a: usize,
    b: Option<usize>,
    c: f64,
}

impl Comp {
    fn sentence(&self, pins: &[String]) -> String {
        let cap = fmt_si(self.c, "F");
        match self.b {
            Some(b) => format!("externally compensated: {cap} between pins {} and {} (the live part is internally compensated)", pins.get(self.a).map(String::as_str).unwrap_or("?"), pins.get(b).map(String::as_str).unwrap_or("?")),
            None => format!("externally compensated: {cap} from pin {} to ground (the live part is internally compensated)", pins.get(self.a).map(String::as_str).unwrap_or("?")),
        }
    }
}

fn compensation_cap(header: &[String]) -> Option<f64> {
    for line in header {
        let l = line.to_ascii_lowercase();
        let Some(i) = l.find("c=").or_else(|| l.find("c =")) else { continue };
        let rest = l[i..].split_once('=').map(|x| x.1).unwrap_or("").trim_start();
        let num: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
        let Ok(v) = num.parse::<f64>() else { continue };
        if v <= 0.0 {
            continue;
        }
        let unit = rest[num.len()..].trim_start();
        let scale = if unit.starts_with("pf") || unit.starts_with('p') {
            1e-12
        } else if unit.starts_with("nf") || unit.starts_with('n') {
            1e-9
        } else if unit.starts_with("uf") || unit.starts_with('u') || unit.starts_with('µ') {
            1e-6
        } else {
            1e-12
        };
        return Some(v * scale);
    }
    None
}

/// The pins that take the 30 pF of the LM101 / LM301 and LM108 / LM308 family, whatever the model's header says: 1 and 8 of
/// the eight-pin package.
fn known_compensation(mpn: &str, pins: &[String]) -> Option<Comp> {
    let m = mpn.to_ascii_lowercase();
    if !["lm101", "lm201", "lm301", "lm108", "lm208", "lm308"].iter().any(|p| m.starts_with(p)) {
        return None;
    }
    let at = |n: &str| pins.iter().position(|p| p == n);
    Some(Comp { a: at("1")?, b: Some(at("8")?), c: 30e-12 })
}

/// Two op-amps in one model (NJU7014: `OUT1 IN-1 IN+1 VSS IN+2 IN-2 OUT2 VDD`): the roles with the second one's pins left
/// open, and the second one's pins in engine order (in+, in-, out, v+, v-).
fn two_channels(pins: &[String]) -> Option<(Vec<&'static str>, Vec<usize>)> {
    let channel = |p: &str| -> Option<(char, &'static str)> {
        let k: String = p.to_ascii_lowercase().chars().filter(|c| *c != '_' && *c != ' ').collect();
        let n = k.chars().find(|c| c.is_ascii_digit())?;
        let k: String = k.chars().filter(|c| !c.is_ascii_digit()).collect();
        let k = k.trim_start_matches('d');
        Some((n, match k {
            "in+" | "+in" | "inp" => "inp",
            "in-" | "-in" | "inn" | "inm" | "fb" => "inn",
            "out" | "vout" => "out",
            _ => return None,
        }))
    };
    let mut roles = vec!["x"; pins.len()];
    let mut second: [Option<usize>; 5] = [None; 5];
    for (i, p) in pins.iter().enumerate() {
        if let Some((n, r)) = channel(p) {
            match n {
                '1' => roles[i] = r,
                '2' => second[["inp", "inn", "out"].iter().position(|x| *x == r)?] = Some(i),
                _ => return None,
            }
            continue;
        }
        roles[i] = match p.to_ascii_lowercase().as_str() {
            "vdd" | "vcc" | "v+" | "vs+" => "vp",
            "vss" | "vee" | "v-" | "vs-" | "gnd" => "vn",
            _ => return None,
        };
    }
    let at = |r: &str| roles.iter().position(|x| *x == r);
    (second[3], second[4]) = (at("vp"), at("vn"));
    ["inp", "inn", "out"].iter().all(|r| at(r).is_some()).then_some(())?;
    Some((roles, second.into_iter().collect::<Option<Vec<_>>>()?))
}

/// The record of a one-channel fit on both channels, each with half of the supply current.
fn both_channels(mut o: EquivOut, second: &[usize]) -> EquivOut {
    if let Some(mut e) = o.equiv.take() {
        if let Some(iq) = e["p"]["iq"].as_f64() {
            e["p"]["iq"] = json!(sig(0.5 * iq));
        }
        let mut two = e.clone();
        two["pins"] = json!(second);
        o.equiv = Some(json!({ "type": "multi", "nodes": 0, "p": {}, "units": [e, two] }));
    }
    o
}

/// The compensation pins of a pin-order line (Apex: `PINOUT ORDER +IN -IN CL OUT +V -V COMP COMP`): one word per pin, over
/// a `PINOUT ORDER CONTINUED` line too (PA05).
fn pinout_compensation(header: &[String], pins: &[String]) -> Option<(usize, usize)> {
    let names = ic::pinout_order_names_continued(header, pins.len()).map(|n| format!("order {}", n.join(" ")));
    header.iter().chain(&names).find_map(|l| {
        let w: Vec<String> = l.trim_start_matches('*').split_whitespace().map(str::to_ascii_lowercase).collect();
        let (label, w) = w.split_at(w.len().checked_sub(pins.len())?);
        label.last().map_or(true, |x| x == "order" || x == "pinout" || x.ends_with(':')).then_some(())?;
        let c: Vec<usize> = (0..w.len()).filter(|&i| matches!(w[i].as_str(), "comp" | "comp1" | "comp2" | "cc" | "cc1" | "cc2")).collect();
        (c.len() == 2).then(|| (c[0], c[1]))
    })
}

fn compensation(header: &[String], pins: &[String], roles: &[&str]) -> Option<Comp> {
    if let Some((a, b)) = pinout_compensation(header, pins) {
        return Some(Comp { a, b: Some(b), c: compensation_cap(header).unwrap_or(30e-12) });
    }
    let text: String = header.join(" ").to_ascii_lowercase();
    if !text.contains("compensat") {
        return None;
    }
    let cap = compensation_cap(header).unwrap_or(30e-12);
    let mut idx: Vec<usize> = vec![];
    for line in header {
        let l = line.trim_start_matches('*').trim().to_ascii_lowercase();
        if !l.contains("compensat") {
            continue;
        }
        for tok in l.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '+' || c == '-' || c == '.' || c == '#')) {
            if tok.is_empty() {
                continue;
            }
            if let Some(k) = pins.iter().position(|p| p.eq_ignore_ascii_case(tok)) {
                if !idx.contains(&k) {
                    idx.push(k);
                }
            }
        }
    }
    if idx.len() >= 2 {
        idx.sort_unstable();
        return Some(Comp { a: idx[0], b: Some(idx[1]), c: cap });
    }
    if idx.len() == 1 {
        return Some(Comp { a: idx[0], b: None, c: cap });
    }
    let xs: Vec<usize> = (0..roles.len()).filter(|&i| roles[i] == "x").collect();
    match xs.len() {
        2 => Some(Comp { a: xs[0], b: Some(xs[1]), c: cap }),
        1 => Some(Comp { a: xs[0], b: None, c: cap }),
        _ => None,
    }
}

/// Run one bench of the vendor deck in `rig`; `comp` adds the compensation capacitor between the DUT nodes of its pins.
/// The bench's `.options` line is dropped (the rig's own options apply); the DUT line is rebuilt from the bench's
/// node list so the subckt pins land on the bench nodes.
fn run(rig: &mut PinRig, b: &Bench, comp: Option<&Comp>) -> Result<Plot, NgFail> {
    let nodes = b.els.iter().find_map(|e| match e {
        El::Dut { nodes } => Some(nodes.clone()),
        _ => None,
    });
    let Some(nodes) = nodes else { return Err(nofail("bench without a DUT")) };
    let mut els = b.els.clone();
    if let Some(c) = comp {
        // the compensation pins are not unknown pins: the bench's 1 MOhm terminations on them would load the
        // compensation node (a Boyle model's high-impedance node can be 1 MOhm or more)
        let skip: Vec<String> = std::iter::once(c.a).chain(c.b).map(|i| format!("RX{i}")).collect();
        els.retain(|e| !matches!(e, El::R { name, .. } if skip.contains(name)));
        if let Some(a) = nodes.get(c.a).cloned() {
            let bb = c.b.and_then(|j| nodes.get(j).cloned()).unwrap_or_else(|| "0".into());
            els.push(El::C { name: "CCOMP".into(), a, b: bb, c: c.c });
        }
    }
    let bb = Bench { els, ..b.clone() };
    let lines = bb.spice_lines('X', &rig.model);
    let src: Vec<String> = lines[1..lines.len().saturating_sub(1)].iter().filter(|l| !l.starts_with("XDUT ")).cloned().collect();
    rig.nodes = nodes;
    rig.run(&b.name, &src, &b.ana.card())
}

/// One bench of the vendor deck as it stands, for the amplifier families beside this one.
pub(super) fn run_bench(rig: &mut PinRig, b: &Bench) -> Result<Plot, NgFail> {
    run(rig, b, None)
}

fn nofail(msg: &str) -> NgFail {
    NgFail { kind: "run", message: msg.into(), deck_line: None, lines: vec![], fatal: false }
}

/// Run a bench; a recoverable ngspice failure gives `None`, a fatal one `Err`.
fn run_opt(rig: &mut PinRig, b: &Bench, comp: Option<&Comp>) -> Result<Option<Plot>, NgFail> {
    match run(rig, b, comp) {
        Ok(p) => Ok(Some(p)),
        Err(f) if f.fatal || rig.dead => Err(f),
        Err(f) => {
            if std::env::var_os("BSPICE_OPAMP_DEBUG").is_some() {
                eprintln!("opamp {}: bench {} failed: {}", rig.model, b.name, f.message.chars().take(160).collect::<String>());
            }
            Ok(None)
        }
    }
}

// ------------------------------------------------------------------------------------------------------ follower search

#[derive(Clone, Debug)]
struct Found {
    /// the subckt pin roles as read from the header / names
    roles: Vec<&'static str>,
    vp: f64,
    vn: f64,
    cm: f64,
    /// 0 for a voltage-feedback follower; the feedback resistor of a current-feedback follower
    rf: f64,
}

/// The follower at three inputs around its bias.
fn near_bench(roles: &[&str], vp: f64, vn: f64, cm: f64, rf: f64) -> Bench {
    let d = if vp - vn < 3.0 { 0.25 } else { 0.5 };
    let mut b = ic::opamp_benches_cm(roles, vp, vn, 1e-3, 0.5, rf, cm, 30).remove(0);
    b.ana = Ana::Dc { src: "VIN".into(), start: cm - d, stop: cm + d, step: d };
    b
}

fn cheap_follow(rig: &mut PinRig, roles: &[&str], vp: f64, vn: f64, cm: f64, rf: f64) -> Result<bool, NgFail> {
    let vs = (vp - vn) / 2.0;
    let b = near_bench(roles, vp, vn, cm, rf);
    ic::opamp_debug(&format!("cheap_follow {} {}/{} roles {:?} rf {:.0}", rig.model, vp, vn, roles, rf));
    match run(rig, &b, None) {
        Ok(p) => Ok(ic::buffer_ok_at(&p, cm, vs)),
        Err(f) if f.fatal || rig.dead => Err(f),
        Err(_) => Ok(false),
    }
}

/// The pin order with one of up to three free pins on the negative, then on the positive supply. A record's supply pins are
/// the first of their role: a free pin before them stays open.
fn control_levels(roles: &[&'static str]) -> Vec<Vec<&'static str>> {
    let free: Vec<usize> = (0..roles.len()).filter(|&i| roles[i] == "x").collect();
    if !(1..=3).contains(&free.len()) {
        return vec![];
    }
    let mut out = vec![];
    for level in ["vn", "vp"] {
        let Some(own) = roles.iter().position(|r| *r == level) else { continue };
        for &i in free.iter().filter(|&&i| i > own) {
            let mut r = roles.to_vec();
            r[i] = level;
            out.push(r);
        }
    }
    out
}

/// Where in the supply range the follower follows, for an input pair that cannot reach mid-supply: one coarse sweep
/// over the rails, the middle of the widest stretch where the output follows the input, checked at three points.
fn find_cm(rig: &mut PinRig, roles: &[&str], vp: f64, vn: f64) -> Result<Option<f64>, NgFail> {
    let mid = (vp + vn) / 2.0;
    let vs = (vp - vn) / 2.0;
    let d = if vs < 1.5 { 0.25 } else { 0.5 };
    let sweep = ic::opamp_benches_cm(roles, vp, vn, 1e-3, -0.1, 0.0, mid, 30).remove(0);
    let Some(p) = run_opt(rig, &sweep, None)? else { return Ok(None) };
    let Some(c) = ic::follower_window(&p, d) else { return Ok(None) };
    let c = (c * 4.0).round() / 4.0;
    if (c - mid).abs() <= 0.05 {
        return Ok(None);
    }
    let mut chk = ic::opamp_benches_cm(roles, vp, vn, 1e-3, 0.5, 0.0, c, 100).remove(0);
    chk.ana = Ana::Dc { src: "VIN".into(), start: c - d, stop: c + d, step: d };
    let Some(p) = run_opt(rig, &chk, None)? else { return Ok(None) };
    Ok(ic::buffer_ok_at(&p, c, vs).then_some(c))
}

/// Try the pin orders and supplies until the model follows as a unity-gain buffer (voltage feedback, `rf = 0`), with a
/// feedback resistor (`rf = 1 kOhm`: a current-feedback amplifier) or at an input bias away from mid-supply.
fn find_follower(rig: &mut PinRig, cands: &[Vec<&'static str>], supplies: &[(f64, f64)], t0: Instant, vfa_only: bool) -> Result<Option<Found>, NgFail> {
    // voltage-feedback follower first: a few pin orders on each supply
    for &(vp, vn) in supplies {
        let mid = (vp + vn) / 2.0;
        for roles in cands.iter().take(6) {
            if t0.elapsed() > Duration::from_secs(25) {
                return Ok(None);
            }
            let br = bench_roles(roles);
            if cheap_follow(rig, &br, vp, vn, mid, 0.0)? {
                return Ok(Some(Found { roles: roles.clone(), vp, vn, cm: mid, rf: 0.0 }));
            }
        }
    }
    // a shutdown or enable pin that holds the part off when it is open (LT1398: active low)
    for &(vp, vn) in supplies.iter().take(3) {
        for roles in cands.iter().take(2).flat_map(|c| control_levels(c)) {
            if t0.elapsed() > Duration::from_secs(30) {
                return Ok(None);
            }
            if cheap_follow(rig, &bench_roles(&roles), vp, vn, (vp + vn) / 2.0, 0.0)? {
                return Ok(Some(Found { roles, vp, vn, cm: (vp + vn) / 2.0, rf: 0.0 }));
            }
        }
    }
    // a part the device-class benches read as a gain amplifier, not a unity-gain follower (`job.mode ==
    // "multi-vfa"`): no current-feedback or off-mid-supply follower probe. Every follower probe here closes a
    // feedback loop around the part, and on a gain amplifier that is a latch the model can hang ngspice on
    // (LT1882 at 15/-15 V with a 1 kOhm feedback resistor); the voltages-feedback pass above is enough to read a
    // real follower, and the vendor's own network gets its turn otherwise
    if vfa_only {
        return Ok(None);
    }
    // current-feedback amplifier: follows only with a resistor in the feedback path
    for &(vp, vn) in supplies {
        let mid = (vp + vn) / 2.0;
        for roles in cands.iter().take(4) {
            if t0.elapsed() > Duration::from_secs(35) {
                return Ok(None);
            }
            let br = bench_roles(roles);
            if cheap_follow(rig, &br, vp, vn, mid, 1e3)? {
                return Ok(Some(Found { roles: roles.clone(), vp, vn, cm: mid, rf: 1e3 }));
            }
        }
    }
    // an input pair that does not reach mid-supply: the follower window
    for &(vp, vn) in supplies.iter().take(4) {
        for roles in cands.iter().take(2) {
            if t0.elapsed() > Duration::from_secs(42) {
                return Ok(None);
            }
            let br = bench_roles(roles);
            if let Some(c) = find_cm(rig, &br, vp, vn)? {
                return Ok(Some(Found { roles: roles.clone(), vp, vn, cm: c, rf: 0.0 }));
            }
        }
    }
    Ok(None)
}

// ------------------------------------------------------------------------------------------------------ op-amp



/// Fit an op-amp that follows as a unity-gain buffer: the follower search (voltage feedback on the device-class
/// supply order, then a current-feedback amplifier with a feedback resistor, then off-mid-supply input windows), and
/// the open-loop / follower fit at the supply that followed. If the first supply gives an over-limit fit, the other
/// supplies are tried as well: a single-supply part whose model is out of spec at the split supply tried first (a 6 V
/// part at +-5 V) can read garbage there and fit at its real 5 V bench; the lowest worst ratio wins.
fn fit_opamp(job: &EquivJob, rig: &mut PinRig, pins: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
    let t0 = Instant::now();
    let header = ic::header_comments_at(&job.path, job.line);
    let body = ic::body_comments_at(&job.path, job.line);
    let mut cands = ic::buffer_roles_from_text(&header, pins.len());
    match two_channels(pins) {
        Some((roles, _)) => cands = vec![roles],
        None => cands.extend(ic::role_candidates_from_text(&job.mpn, Class::Opamp, pins, &header, &body)),
    }
    // a pin order against the header is refused once it follows (`pins_recognised`): not tried, so its probe cannot stop
    // ngspice either (CLC501)
    if let Some(s) = ic::stated_pin_roles(&header, pins, Class::Opamp) {
        if cands.iter().any(|c| roles_agree(&s, c)) {
            cands.retain(|c| roles_agree(&s, c));
        }
    }
    let supplies = ic::opamp_supply_order(&job.mpn, &header);
    let Some(found) = find_follower(rig, &cands, &supplies, t0, job.mode == "multi-vfa")? else {
        *why = Some("opamp-follower: does not follow as a unity-gain buffer in any pin order at +-5, +-15, +-2.5, 5 or +-40 V (a gain, instrumentation, variable-gain or fully differential amplifier); no op-amp stand-in".into());
        return Ok(None);
    };
    if !pins_recognised(&header, pins, &found.roles, why) {
        return Ok(None);
    }
    ic::opamp_debug(&format!("opamp {}: roles {:?} supply {}/{} cm {:.3} rf {:.0} cands {}", job.mpn, found.roles, found.vp, found.vn, found.cm, found.rf, cands.len()));
    let mut best: Option<(EquivOut, f64)> = None;
    let mut tried: Vec<(f64, f64)> = vec![(found.vp, found.vn)];
    match fit_opamp_found(job, rig, pins, &found, &header, why)? {
        Some(o) if !o.over_limit => return Ok(Some(o)),
        Some(o) => best = Some((o.clone(), o.err)),
        None => {
            // the voltage-feedback reading failed: a current-feedback amplifier (its low-impedance inverting pin broke
            // the CMRR bench, or the loop only closes with a feedback resistor), or a part whose "inverting" pin is no
            // differential pair (a buffer: the role is mapped onto the output, and the follower response read with
            // Rf = 1 kOhm). A fixed-gain amplifier ("opamp-gain") is not read this way.
            let w = why.clone().unwrap_or_default();
            let buffer = w.contains("opamp-diffpair");
            let can = buffer || w.contains("opamp-cfa") || w.contains("opamp-class") || w.contains("no loop crossover") || w.contains("opamp-fit") || w.contains("follower-pins");
            if can {
                let roles: Vec<&'static str> = if buffer { found.roles.iter().map(|r| if *r == "inn" { "out" } else { *r }).collect() } else { found.roles.clone() };
                let f_cfa = Found { roles, vp: found.vp, vn: found.vn, cm: found.cm, rf: 1e3 };
                if let Some(o) = fit_follower(job, rig, pins, &f_cfa, None, !buffer, why)? {
                    if !o.over_limit {
                        return Ok(Some(o));
                    }
                    best = Some((o.clone(), o.err));
                }
            }
        }
    }
    // the first supply was over its limit (or gave no fit): the other supplies; a pin order the header puts first and that
    // follows is the pin order
    if cands.first() == Some(&found.roles) {
        cands.truncate(1);
    }
    for &(vp, vn) in &supplies {
        // a part that follows at 15 V or less is not driven at 40 V, nor one that follows on 10 V at 1.8 V (CLC501, OPA693:
        // ngspice hangs there)
        let far = vp > 16.0 && found.vp < 16.0 || (vp - vn) < 0.3 * (found.vp - found.vn);
        if far || tried.iter().any(|(a, b)| (*a - vp).abs() < 0.01 && (*b - vn).abs() < 0.01) {
            continue;
        }
        if t0.elapsed() > Duration::from_secs(40) {
            break;
        }
        let mid = (vp + vn) / 2.0;
        let mut f2: Option<Found> = None;
        for (rf, take) in [(0.0, 8usize), (1e3, 5usize)] {
            for roles in cands.iter().take(take) {
                if t0.elapsed() > Duration::from_secs(45) {
                    break;
                }
                let br = bench_roles(roles);
                if cheap_follow(rig, &br, vp, vn, mid, rf)? {
                    f2 = Some(Found { roles: roles.clone(), vp, vn, cm: mid, rf });
                    break;
                }
            }
            if f2.is_some() {
                break;
            }
        }
        let Some(f2) = f2 else { continue };
        tried.push((f2.vp, f2.vn));
        ic::opamp_debug(&format!("opamp {}: retry supply {}/{} rf {:.0}", job.mpn, f2.vp, f2.vn, f2.rf));
        if let Some(o) = fit_opamp_found(job, rig, pins, &f2, &header, why)? {
            if !o.over_limit {
                return Ok(Some(o));
            }
            if best.as_ref().map_or(true, |b| o.err < b.1) {
                best = Some((o.clone(), o.err));
            }
        }
    }
    if let Some((o, _)) = best {
        return Ok(Some(o));
    }
    if why.is_none() {
        *why = Some("opamp-fit: the vendor model gives no usable open-loop fit (no crossing or no gain)".into());
    }
    Ok(None)
}

fn fit_opamp_found(job: &EquivJob, rig: &mut PinRig, pins: &[String], found: &Found, header: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
    let br = bench_roles(&found.roles);
    let comp = compensation(header, pins, &found.roles).or_else(|| known_compensation(&job.mpn, pins));
    let vs = (found.vp - found.vn) / 2.0;

    // --- open-loop AC: compensation choice, then the cross-check at 1 GHz and, for a fast part, at 100 GHz
    let ol_bench = |fmax: f64| -> Bench {
        let mut b = ic::opamp_benches_cm(&br, found.vp, found.vn, 1e-3, 0.5, found.rf, found.cm, 100).remove(1);
        b.ana = Ana::Ac { f1: 0.1, f2: fmax, ppd: 20 };
        b
    };
    let ol_measure = |p: &Plot| -> BTreeMap<String, f64> {
        ic::opamp_measures_full(&[Plot::default(), p.clone()], found.vp, found.vn, found.cm)
    };
    let mut comp_used: Option<Comp> = None;
    let mut ol_plot: Option<Plot> = None;
    let mut m: BTreeMap<String, f64> = BTreeMap::new();
    let mut f_max = 1e9;
    if let Some(c0) = &comp {
        // the header's value first, then the standard values: the smallest one with a crossing and at least 10 degrees
        // of phase margin (the live part has internal compensation)
        let mut caps: Vec<f64> = vec![c0.c];
        caps.extend(COMP_CAPS.iter().cloned().filter(|c| (*c - c0.c).abs() > c0.c * 0.05));
        for cap in caps {
            let c = Comp { a: c0.a, b: c0.b, c: cap };
            let Some(p) = run_opt(rig, &ol_bench(1e9), Some(&c))? else { continue };
            let m2 = ol_measure(&p);
            let ok = m2.get("gbw").is_some() && m2.get("pm").is_some_and(|pm| *pm > 10.0 && *pm <= 90.5);
            if ok || comp_used.is_none() {
                comp_used = Some(c);
                ol_plot = Some(p);
                m = m2;
            }
            if ok {
                break;
            }
        }
        // a header's small compensation that does not reach 10 degrees: the last try stands
    } else {
        ol_plot = run_opt(rig, &ol_bench(1e9), None)?;
        if let Some(p) = &ol_plot {
            m = ol_measure(p);
        }
    }
    if m.get("gbw").is_none() {
        // a high-speed amplifier whose crossing lies above 1 GHz: a wider sweep reads it
        if let Some(p) = run_opt(rig, &ol_bench(1e11), comp_used.as_ref())? {
            let m2 = ol_measure(&p);
            if m2.get("gbw").is_some() {
                ol_plot = Some(p);
                m = m2;
                f_max = 1e11;
            }
        }
    }
    if m.get("gbw").is_none() {
        // a candidate with a real inverting pin whose open-loop gain is near 0 dB is not a differential pair (a wrong
        // pin order, or a model that does not work at this supply): the device-class bench says the same. A buffer
        // has no inverting pin (a0 near 0 dB is expected); a current-feedback amplifier is tried with a feedback
        // resistor (rf > 0).
        let inn = found.roles.iter().position(|r| *r == "inn");
        let outp = found.roles.iter().position(|r| *r == "out");
        if found.rf == 0.0 && inn.is_some() && inn != outp {
            let a0 = m.get("a0_db").copied().unwrap_or(0.0);
            if a0 < 40.0 {
                *why = Some(format!("opamp-diffpair: open-loop gain {a0:.2} dB: the pins chosen do not form a differential pair (a wrong pin order, or a model that does not work at this supply); no op-amp fit"));
                return Ok(None);
            }
        }
        // no voltage-feedback crossing: a current-feedback amplifier or a closed-loop buffer, fitted on the follower
        // response
        ic::opamp_debug(&format!("opamp {}: no open-loop crossing, follower fit; m {:?}", job.mpn, m));
        return fit_follower(job, rig, pins, &found, comp_used.as_ref(), found.rf > 0.0, why);
    }
    // an open-loop gain under 40 dB (100 V/V) is a fixed-gain / instrumentation amplifier, not an op-amp (the same
    // gate `sanitize_fit` applies); fitting a stand-in to such a part would be a gain stage, not an op-amp
    if let Some(a) = m.get("a0_db").copied() {
        if a < 40.0 {
            *why = Some(format!("opamp-gain: open-loop gain {a:.1} dB (a fixed-gain / instrumentation amplifier, not an op-amp); no op-amp stand-in"));
            return Ok(None);
        }
    }
    if std::env::var_os("BSPICE_OPAMP_DEBUG").is_some() {
        ic::opamp_debug(&format!("opamp {}: openloop m {:?}", job.mpn, m));
    }

    // --- the full bench set at the step time the crossing sets
    let gbw = m.get("gbw").copied().unwrap_or(1e6);
    let slew = m.get("slew").copied().unwrap_or(gbw * 0.5).max(1.0);
    let t_step = (20.0 / gbw).clamp(2e-6, 20e-3).max(4.0 / slew);
    let mut benches = ic::opamp_benches_cm(&br, found.vp, found.vn, t_step, 0.5, found.rf, found.cm, 100);
    if f_max != 1e9 {
        benches[1].ana = Ana::Ac { f1: 0.1, f2: f_max, ppd: 20 };
    }
    let mut plots: Vec<Plot> = vec![Plot::default(); 7];
    if let Some(p) = ol_plot {
        plots[1] = p;
    }
    // the step and the offset first: with the open loop they are a fit, whatever the benches after them do
    if let Some(p) = run_opt(rig, &benches[3], comp_used.as_ref())? {
        plots[3] = p;
    }
    let near = run_opt(rig, &near_bench(&br, found.vp, found.vn, found.cm, found.rf), comp_used.as_ref())?;
    // the 100-point swing sweep past the rails; a model that does not converge there is swept inside the rails
    let inside = ic::opamp_benches_cm(&br, found.vp, found.vn, t_step, -0.3, found.rf, found.cm, 100).remove(0);
    for (i, b) in [(0usize, &benches[0]), (0, &inside), (2, &benches[2]), (4, &benches[4]), (5, &benches[5]), (6, &benches[6])] {
        if i == 0 && plots[0].get("v(bsout)").is_some() {
            continue;
        }
        match run_opt(rig, b, comp_used.as_ref()) {
            Ok(Some(p)) => plots[i] = p,
            Ok(None) => {}
            // this bench stopped ngspice for good (OPA549: the sweep past the rails); the fit rests on the ones before it
            Err(e) => {
                ic::opamp_debug(&format!("opamp {}: {} stopped ngspice: {}", job.mpn, b.name, e.message));
                break;
            }
        }
    }
    let swept = plots[0].get("v(bsout)").is_some();
    if let (false, Some(p)) = (swept, near) {
        plots[0] = p;
    }
    let mut m = ic::opamp_measures_full(&plots, found.vp, found.vn, found.cm);
    if !swept {
        for k in ["headroom", "vout_max", "vout_min"] {
            m.remove(k);
        }
    }
    // a current-feedback amplifier can read as a voltage-feedback one, above 2 GHz or without phase margin (CLC404:
    // 554 MHz, -84 deg): 1 kOhm in the feedback path takes its loop gain down, and leaves a voltage-feedback part's
    // product where it is
    let suspect = m.get("gbw").is_some_and(|g| *g > 2e9 || (*g > 2e7 && m.get("pm").is_some_and(|p| *p < 20.0)));
    if let (Some(lf), true, true) = (m.get("gbw_lf"), found.rf == 0.0 && !rig.dead, suspect) {
        let b = ic::resistor_in_loop(ic::opamp_benches_cm(&br, found.vp, found.vn, 1e-3, 0.5, 0.0, found.cm, 100).remove(1));
        let with = run_opt(rig, &b, comp_used.as_ref())?.and_then(|p| ol_measure(&p).get("gbw_lf").copied());
        if with.is_some_and(|w| w < 0.5 * lf) {
            *why = Some("opamp-cfa: 1 kOhm in the feedback path takes the loop gain down: a current-feedback amplifier; read on the follower response with a feedback resistor instead".into());
            return Ok(None);
        }
    }
    // a current-feedback amplifier read as a voltage-feedback one: its inverting pin is a low-impedance buffer
    // output, which shorts the CMRR bench's difference amplifier (the reading collapses below 20 dB) and makes the
    // open-loop phase meaningless. The follower path with a feedback resistor is the CFA's proper configuration.
    if m.get("cmrr_db").is_some_and(|c| *c < 20.0) {
        *why = Some("opamp-cfa: the inverting pin is low impedance (the CMRR bench reads under 20 dB): a current-feedback amplifier; read on the follower response with a feedback resistor instead".into());
        return Ok(None);
    }
    if let Some(w) = class_violation(m.get("gbw").copied().unwrap_or(gbw), Some(m.get("slew").copied().unwrap_or(slew)), m.get("vos").copied()) {
        *why = Some(w);
        return Ok(None);
    }
    let Some(fit) = ic::fit_opamp_at_fmax(&m, &found.roles, found.vp, found.vn, found.cm, t_step, found.rf, f_max) else {
        if std::env::var_os("BSPICE_OPAMP_DEBUG").is_some() {
            ic::opamp_debug(&format!("opamp {}: fit none; m {:?} t_step {}", job.mpn, m, t_step));
        }
        *why = Some("opamp-fit: the vendor model gives no usable open-loop fit (no crossing or no gain)".into());
        return Ok(None);
    };
    let (key, worst) = worst_key(&fit.norm);
    if std::env::var_os("BSPICE_OPAMP_DEBUG").is_some() {
        ic::opamp_debug(&format!("opamp {}: fit norm {:?} params {:?} err {:?}", job.mpn, fit.norm, fit.params, fit.err));
    }
    let mut extra = String::new();
    if let Some(c) = &comp_used {
        extra.push_str(&format!("; {}", c.sentence(pins)));
    }
    if f_max != 1e9 {
        extra.push_str(&format!("; open-loop sweep to {}", fmt_si(f_max, "Hz")));
    }
    let mut how = format!(
        "op-amp: GBW {}, PM {}, slew {}, Aol {}, Vos {}, Ib {}, Iq {}, CMRR {}, PSRR {}, Isc {}, swing {} / {} V at {} V; fitted to the vendor model's benches; worst error {:.0} % of the limit ({}){}",
        fmt_si(m.get("gbw").copied().unwrap_or(gbw), "Hz"),
        m.get("pm").map(|p| format!("{p:.0} deg")).unwrap_or_else(|| "not measured".into()),
        fmt_si(m.get("slew").copied().unwrap_or(slew), "V/s"),
        m.get("a0_db").map(|a| format!("{a:.1} dB")).unwrap_or_else(|| "not measured".into()),
        m.get("vos").map(|v| fmt_si(*v, "V")).unwrap_or_else(|| "not measured".into()),
        m.get("ib").map(|v| fmt_si(*v, "A")).unwrap_or_else(|| "not measured".into()),
        m.get("iq").map(|v| fmt_si(*v, "A")).unwrap_or_else(|| "not measured".into()),
        m.get("cmrr_db").map(|v| format!("{v:.0} dB")).unwrap_or_else(|| "not measured".into()),
        m.get("psrr_db").map(|v| format!("{v:.0} dB")).unwrap_or_else(|| "not measured".into()),
        m.get("isc").map(|v| fmt_si(*v, "A")).unwrap_or_else(|| "not measured".into()),
        m.get("vout_max").map(|v| format!("{v:.2}")).unwrap_or_else(|| "?".into()),
        m.get("vout_min").map(|v| format!("{v:.2}")).unwrap_or_else(|| "?".into()),
        vs,
        worst * 100.0,
        key,
        extra
    );
    if worst > 1.0 {
        how.push_str(" Over the limit.");
    }
    let mut o = record(job, fit, worst, how);
    if !swept {
        o.how.push_str(" Output swing not measured.");
    }
    Ok(Some(o))
}

/// The follower response H(jw) = Vout / Vin at the loop crossover: the frequency where Re(H) = 0.5 (|T| = 1 for the
/// loop gain T = H / (1 - H) of a unity-feedback follower) and the phase margin there (`pm_loop` = 180 deg + arg T,
/// folded to (-180, 180]). Also `f3db`, `pm_cl` and `peak_db` from [`follower_measures`], for the fit sentence.
fn loop_measures(p: &Plot) -> BTreeMap<String, f64> {
    let mut m = follower_measures(p);
    let (Some(vo), Some(vi)) = (p.cget("v(bsout)"), p.cget("v(bsinp)")) else { return m };
    if vo.len() != p.x.len() || vi.len() != p.x.len() || p.x.len() < 3 {
        return m;
    }
    let h: Vec<(f64, f64)> = vo
        .iter()
        .zip(vi)
        .map(|(a, b)| {
            let d = b.0 * b.0 + b.1 * b.1;
            if d <= 0.0 {
                (0.0, 0.0)
            } else {
                ((a.0 * b.0 + a.1 * b.1) / d, (a.1 * b.0 - a.0 * b.1) / d)
            }
        })
        .collect();
    let mut k = None;
    for i in 1..h.len() {
        if h[i].0 <= 0.5 && h[i - 1].0 > 0.5 {
            k = Some(i);
            break;
        }
    }
    let Some(k) = k else { return m };
    let lf = |f: f64| f.max(1e-9).log10();
    let t = ((0.5 - h[k - 1].0) / (h[k].0 - h[k - 1].0)).clamp(0.0, 1.0);
    let fc = 10f64.powf(lf(p.x[k - 1]) + t * (lf(p.x[k]) - lf(p.x[k - 1])));
    let hh = (h[k - 1].0 + t * (h[k].0 - h[k - 1].0), h[k - 1].1 + t * (h[k].1 - h[k - 1].1));
    let (a, b) = hh;
    let (c, d) = (1.0 - a, -b);
    let den = c * c + d * d;
    let mut pm = 0.0;
    if den > 0.0 {
        let t_re = (a * c + b * d) / den;
        let t_im = (b * c - a * d) / den;
        pm = 180.0 + t_im.atan2(t_re).to_degrees();
        while pm > 180.0 {
            pm -= 360.0;
        }
        while pm < -180.0 {
            pm += 360.0;
        }
    }
    m.insert("f_c".into(), fc);
    m.insert("pm_loop".into(), pm);
    // |T| = |H / (1 - H)| a decade below the crossover and at the lowest frequency
    let loop_gain = |k: usize| h[k].0.hypot(h[k].1) / (1.0 - h[k].0).hypot(h[k].1).max(1e-12);
    m.insert("t_dc".into(), loop_gain(0));
    if let Some(k) = (1..p.x.len()).find(|&k| p.x[k] >= fc / 10.0) {
        let u = ((lf(fc) - 1.0 - lf(p.x[k - 1])) / (lf(p.x[k]) - lf(p.x[k - 1]))).clamp(0.0, 1.0);
        m.insert("t_lf".into(), loop_gain(k - 1).powf(1.0 - u) * loop_gain(k).powf(u));
    }
    m
}

/// Fit a voltage-feedback stand-in to a current-feedback amplifier or a closed-loop buffer, which have no open-loop
/// voltage-feedback crossing to read. The vendor's follower response H(jw) gives the loop crossover (Re H = 0.5, T =
/// H / (1 - H)) as the GBW target and the phase margin there as the PM target; the follower benches give slew, offset,
/// bias current, supply current, output swing, PSRR and output current. A current-feedback amplifier becomes
/// [`ic::Cfa::record`], whose loop answers to the feedback resistor, where the resistance of its inverting input can be
/// read. The targets are handed to `ic::fit_opamp_at`,
/// which tunes the engine's open-loop crossing and phase margin to them (the engine's follower loop gain is its
/// open-loop gain). CMRR and open-loop gain are not measured for such a part: a buffer has no differential input pair,
/// and the stand-in's open-loop gain is 100 dB.
fn fit_follower(job: &EquivJob, rig: &mut PinRig, pins: &[String], found: &Found, comp: Option<&Comp>, cfa: bool, why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
    let (vp, vn, cm, rf) = (found.vp, found.vn, found.cm, found.rf);
    let vs = (vp - vn) / 2.0;
    let br = bench_roles(&found.roles);
    let cl_v = cl_bench(&br, vp, vn, cm, rf);
    let Some(pc) = run_opt(rig, &cl_v, comp)? else {
        *why = Some("follower-fit: the closed-loop AC bench did not run".into());
        return Ok(None);
    };
    let fv = loop_measures(&pc);
    if std::env::var_os("BSPICE_OPAMP_DEBUG").is_some() {
        ic::opamp_debug(&format!("opamp {}: follower loop {:?}", job.mpn, fv));
    }
    let (Some(fc_v), Some(pm_v)) = (fv.get("f_c").copied(), fv.get("pm_loop").copied()) else {
        *why = Some("follower-fit: the follower response has no loop crossover (Re H = 0.5) below 100 GHz".into());
        return Ok(None);
    };
    let mut t_step = (20.0 / fc_v).clamp(2e-6, 20e-3);
    let mut edge = ic::STEP_EDGE;
    let follower_benches = |ts: f64, edge: f64| {
        let mut b = ic::opamp_benches_cm(&br, vp, vn, ts, 0.5, rf, cm, 100);
        b[3] = ic::with_edge(b[3].clone(), edge);
        b
    };
    let get = |rig: &mut PinRig, bs: &[Bench], ts: f64| -> Result<Option<BTreeMap<String, f64>>, NgFail> {
        let mut plots: Vec<Plot> = vec![Plot::default(); 7];
        for i in [0usize, 3, 5, 6] {
            if let Some(p) = run_opt(rig, &bs[i], comp)? {
                plots[i] = p;
            }
        }
        if plots[0].get("v(bsout)").is_none() {
            // the swing sweep past the rails did not converge: once inside the rails
            let b = ic::opamp_benches_cm(&br, vp, vn, ts, -0.3, rf, cm, 100).remove(0);
            if let Some(p) = run_opt(rig, &b, comp)? {
                plots[0] = p;
            }
        }
        Ok(Some(ic::opamp_measures_full(&plots, vp, vn, cm)))
    };
    let Some(mut m) = get(rig, &follower_benches(t_step, edge), t_step)? else {
        *why = Some("follower-fit: the follower benches did not run".into());
        return Ok(None);
    };
    let fast = m.get("slew").map_or(edge, |s| ic::edge_for(*s, (vp - vn) / 2.0));
    if fast < edge {
        if let Some(p) = run_opt(rig, &follower_benches(t_step, fast)[3], comp)? {
            let step = ic::opamp_measures_full(&[Plot::default(), Plot::default(), Plot::default(), p], vp, vn, cm);
            if let Some(s) = step.get("slew") {
                edge = fast;
                m.insert("slew".into(), *s);
            }
        }
    }
    ic::opamp_debug(&format!("opamp {}: follower benches {:?} edge {edge:e}", job.mpn, m));
    // sanity: wrong follower pins can look like a follower while the input sinks amperes or the supply current is
    // nonsense (e.g. a model that does not work at the supply the follower was found at)
    let sane = m.get("ib").map_or(true, |x| x.abs() <= 1e-2) && m.get("iq").map_or(true, |x| x.abs() <= 1.0) && m.get("vos").map_or(true, |x| x.abs() <= 0.5) && m.get("slew").map_or(true, |x| *x <= 1e10);
    if !sane {
        *why = Some(format!("follower-pins: the follower pins chosen give implausible bias / supply / offset / slew figures ({:?}); no op-amp stand-in", m));
        return Ok(None);
    }
    // a slew-limited part needs 4 / slew of step time: rerun the step bench when the measured slew asks for more
    if let Some(s) = m.get("slew").copied().filter(|s| s.is_finite() && *s > 0.0) {
        let want = 4.0 / s;
        if want > t_step * 1.2 {
            t_step = want.clamp(2e-6, 20e-3);
            if let Some(m2) = get(rig, &follower_benches(t_step, edge), t_step)? {
                m = m2;
            }
        }
    }
    m.insert("gbw".into(), fc_v);
    m.insert("pm".into(), pm_v);
    // the loop gain of the follower a decade below the crossover (the gain-bandwidth product) and at the start of the
    // sweep (the open-loop gain); a follower without a readable gain error gets 100 dB
    for (k, v) in [("gbw_lf", fv.get("t_lf").map(|t| t * fc_v / 10.0)), ("a0_db", fv.get("t_dc").map(|t| 20.0 * t.log10()).filter(|a| (40.0..140.0).contains(a)))] {
        if let Some(v) = v {
            m.insert(k.into(), v);
        }
    }
    m.entry("a0_db".into()).or_insert(100.0);
    if let Some(w) = class_violation(fc_v, m.get("slew").copied(), m.get("vos").copied()) {
        *why = Some(w);
        return Ok(None);
    }
    let cfa_record = if cfa && rf > 0.0 { input_resistor(rig, &br, vp, vn, cm, comp)?.map(|rinn| ic::Cfa { rinn, rf }) } else { None };
    let Some(fit) = ic::fit_opamp_as(&m, &found.roles, (vp, vn, cm), (t_step, edge), rf, sweep_end(fc_v), cfa_record) else {
        if std::env::var_os("BSPICE_OPAMP_DEBUG").is_some() {
            ic::opamp_debug(&format!("opamp {}: follower fit none; target {:?}", job.mpn, m));
        }
        *why = Some("follower-fit: the engine op-amp did not run the fit benches".into());
        return Ok(None);
    };
    let (key, worst) = worst_key(&fit.norm);
    if std::env::var_os("BSPICE_OPAMP_DEBUG").is_some() {
        ic::opamp_debug(&format!("opamp {}: follower fit norm {:?} params {:?} err {:?}", job.mpn, fit.norm, fit.params, fit.err));
    }
    let mode = if cfa { "current-feedback amplifier" } else { "closed-loop buffer" };
    let rfs = if rf > 0.0 { format!(" (read with Rf {} in the feedback path)", fmt_si(rf, "Ohm")) } else { String::new() };
    let mut how = format!(
        "op-amp stand-in for a {mode}, fitted to the follower response{rfs}: loop crossover {} (GBW limit), phase margin {} there (from T = H / (1 - H)); closed-loop -3 dB {}; slew {}, Vos {}, Ib {}, Iq {}, PSRR {}, Isc {}, swing {} / {} V at {} V; worst error {:.0} % of the limit ({})",
        fmt_si(fc_v, "Hz"),
        format!("{pm_v:.0} deg"),
        fv.get("f3db").map(|f| fmt_si(*f, "Hz")).unwrap_or_else(|| "not measured".into()),
        fmt_si(m.get("slew").copied().unwrap_or(1.0), "V/s"),
        m.get("vos").map(|v| fmt_si(*v, "V")).unwrap_or_else(|| "not measured".into()),
        m.get("ib").map(|v| fmt_si(*v, "A")).unwrap_or_else(|| "not measured".into()),
        m.get("iq").map(|v| fmt_si(*v, "A")).unwrap_or_else(|| "not measured".into()),
        m.get("psrr_db").map(|v| format!("{v:.0} dB")).unwrap_or_else(|| "not measured".into()),
        m.get("isc").map(|v| fmt_si(*v, "A")).unwrap_or_else(|| "not measured".into()),
        m.get("vout_max").map(|v| format!("{v:.2}")).unwrap_or_else(|| "?".into()),
        m.get("vout_min").map(|v| format!("{v:.2}")).unwrap_or_else(|| "?".into()),
        vs,
        worst * 100.0,
        key
    );
    if let Some(c) = comp {
        how.push_str(&format!("; {}", c.sentence(pins)));
    }
    if worst > 1.0 {
        how.push_str(" Over the limit.");
    }
    let eq = cfa_record.and_then(|c| {
        how.push_str(&format!("; inverting input {}", fmt_si(c.rinn, "Ohm")));
        c.record(&fit.params, &fit.pinmap, pins.len())
    });
    let mut o = record(job, fit, worst, how);
    if eq.is_some() {
        o.equiv = eq;
    }
    Ok(Some(o))
}

/// The resistance of a current-feedback amplifier's inverting input: 1 kOhm in its path takes the loop gain at low
/// frequency down by 1 + 1 kOhm / Rinn.
fn input_resistor(rig: &mut PinRig, br: &[&str], vp: f64, vn: f64, cm: f64, comp: Option<&Comp>) -> Result<Option<f64>, NgFail> {
    let open = ic::opamp_benches_cm(br, vp, vn, 1e-3, 0.5, 0.0, cm, 100).remove(1);
    let mut gain = [0.0f64; 2];
    for (g, mut b) in gain.iter_mut().zip([open.clone(), ic::resistor_in_loop(open)]) {
        b.ana = Ana::Ac { f1: 0.1, f2: 1.0, ppd: 5 };
        let Some(v) = run_opt(rig, &b, comp)?.and_then(|p| p.cget("v(bsout)").and_then(|v| v.first().copied())) else { return Ok(None) };
        *g = v.0.hypot(v.1);
    }
    let r = 1e3 / (gain[0] / gain[1] - 1.0);
    ic::opamp_debug(&format!("opamp: loop gain {:.1} without and {:.1} with 1 kOhm: inverting input {r:.2} Ohm", gain[0], gain[1]));
    Ok((0.5..500.0).contains(&r).then_some(r))
}

/// Where the engine's open-loop sweep ends for a loop that crosses at `fc`: the crossing has to lie inside it, or the
/// crossing, the product and the margin are not judged at all (AD8003: 1.2 GHz).
fn sweep_end(fc: f64) -> f64 {
    if fc > 3e8 { 1e11 } else { 1e9 }
}

/// The closed-loop follower AC bench: VIN AC 1 V at the input bias, the output on 10 kOhm, the feedback resistor when
/// the part is a current-feedback amplifier.
fn cl_bench(roles: &[&str], vp: f64, vn: f64, cm: f64, rf: f64) -> Bench {
    let (nodes, extra) = follower_nodes(roles, rf);
    let mut els = vec![
        El::V { name: "VP".into(), p: "bsvp".into(), n: "0".into(), src: Src::Dc(vp) },
        El::V { name: "VN".into(), p: "bsvn".into(), n: "0".into(), src: Src::Dc(vn) },
        El::V { name: "VIN".into(), p: "bsinp".into(), n: "0".into(), src: Src::Ac(cm) },
        El::R { name: "RL".into(), a: "bsout".into(), b: "0".into(), r: 10e3 },
    ];
    if rf > 0.0 {
        els.push(El::R { name: "RFB".into(), a: "bsout".into(), b: "bsfb".into(), r: rf });
    }
    els.push(El::Dut { nodes });
    els.extend(extra);
    // 10 Hz to 100 GHz at 20 points per decade: the loop crossover of a fast current-feedback amplifier can sit at
    // a few GHz; the -3 dB point and Re H = 0.5 are interpolated in log frequency
    Bench { name: "cl".into(), els, ana: Ana::Ac { f1: 10.0, f2: 1e11, ppd: 20 }, reltol: 1e-4 }
}

/// The follower response from a closed-loop AC plot: `f3db` (closed-loop -3 dB frequency), `pm_cl` (phase margin at it
/// from the loop gain T = H / (1 - H), H = Vout / Vin: 180 deg + arg T, folded to (-180, 180]) and `peak_db` (the
/// largest gain above the low-frequency gain).
fn follower_measures(p: &Plot) -> BTreeMap<String, f64> {
    let mut m = BTreeMap::new();
    let (Some(vo), Some(vi)) = (p.cget("v(bsout)"), p.cget("v(bsinp)")) else { return m };
    if vo.len() != p.x.len() || vi.len() != p.x.len() || p.x.len() < 3 {
        return m;
    }
    let h: Vec<(f64, f64)> = vo
        .iter()
        .zip(vi)
        .map(|(a, b)| {
            let d = b.0 * b.0 + b.1 * b.1;
            if d <= 0.0 {
                (0.0, 0.0)
            } else {
                ((a.0 * b.0 + a.1 * b.1) / d, (a.1 * b.0 - a.0 * b.1) / d)
            }
        })
        .collect();
    let mag: Vec<f64> = h.iter().map(|(re, im)| re.hypot(*im)).collect();
    let gain = mag.first().copied().unwrap_or(0.0);
    if !(gain > 0.0) {
        return m;
    }
    let target = gain / 2f64.sqrt();
    let mut k = None;
    for i in 1..mag.len() {
        if mag[i] <= target && mag[i - 1] > target {
            k = Some(i);
            break;
        }
    }
    let Some(k) = k else { return m };
    let lf = |f: f64| f.max(1e-9).log10();
    let t = (lf(target) - lf(mag[k - 1])) / (lf(mag[k]) - lf(mag[k - 1])).max(1e-12);
    let t = t.clamp(0.0, 1.0);
    let f3 = 10f64.powf(lf(p.x[k - 1]) + t * (lf(p.x[k]) - lf(p.x[k - 1])));
    let hh = (h[k - 1].0 + t * (h[k].0 - h[k - 1].0), h[k - 1].1 + t * (h[k].1 - h[k - 1].1));
    let (a, b) = hh;
    let (c, d) = (1.0 - a, -b);
    let den = c * c + d * d;
    let mut pm = 90.0;
    if den > 0.0 {
        let t_re = (a * c + b * d) / den;
        let t_im = (b * c - a * d) / den;
        pm = 180.0 + t_im.atan2(t_re).to_degrees();
        while pm > 180.0 {
            pm -= 360.0;
        }
        while pm < -180.0 {
            pm += 360.0;
        }
    }
    let peak = mag.iter().cloned().fold(0.0, f64::max);
    m.insert("f3db".into(), f3);
    m.insert("pm_cl".into(), pm);
    m.insert("peak_db".into(), 20.0 * (peak / gain).max(1e-12).log10());
    m
}

// ------------------------------------------------------------------------------------------------------ comparator

fn fit_comparator(job: &EquivJob, rig: &mut PinRig, pins: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
    let t0 = Instant::now();
    let header = ic::header_comments_at(&job.path, job.line);
    let body = ic::body_comments_at(&job.path, job.line);
    let cands = ic::role_candidates_from_text(&job.mpn, Class::Comparator, pins, &header, &body);
    for (vp, vn) in COMP_SUPPLIES {
        // a part whose pins are net names (an eSim schematic subcircuit) has its working order further down the
        // conventional list; the old bench tried them all, the time budget bounds it here
        for roles in cands.iter().take(24) {
            if t0.elapsed() > Duration::from_secs(45) {
                *why = Some("comparator-search: the time budget ran out before a switching pin order was found".into());
                return Ok(None);
            }
            // coarse threshold first: a wrong pin order costs one short sweep
            let benches = ic::comparator_benches_at(roles, vp, vn);
            let mut cheap = benches[0].clone();
            if let Ana::Dc { start, stop, step, .. } = &mut cheap.ana {
                *step = if ic::comparator_kind(roles) == ic::CompKind::Single { (*stop - *start) / 125.0 } else { 0.04 };
            }
            let Some(p) = run_opt(rig, &cheap, None)? else { continue };
            let mc = ic::comparator_measures_for(std::slice::from_ref(&p), roles);
            if !ic::comparator_ok_roles(&mc, vp, vn, roles) {
                continue;
            }
            if ic::comparator_kind(roles) != ic::CompKind::Normal {
                *why = Some(match ic::comparator_kind(roles) {
                    ic::CompKind::Single => "single-input comparator with an internal reference: no 5-pin comparator stand-in".into(),
                    _ => "differential-output comparator: no 5-pin comparator stand-in".into(),
                });
                return Ok(None);
            }
            // fine threshold sweep, step, output-drive bench
            let mut plots = vec![];
            for b in &benches {
                plots.push(run_opt(rig, b, None)?.unwrap_or_default());
            }
            let m = ic::comparator_measures_for(&plots, roles);
            if !ic::comparator_ok_roles(&m, vp, vn, roles) {
                continue;
            }
            let Some(fit) = ic::fit_comparator_at(&m, roles, vp, vn) else {
                *why = Some("comparator-fit: no delay measured on the step bench".into());
                continue;
            };
            let (key, worst) = worst_key(&fit.norm);
            let mut how = format!(
                "comparator: delay {}, threshold {}, output high {}, output low {}, supply current {}, {} pull-up (10 kOhm, {} V){}; fitted to the vendor model's benches; worst error {:.0} % of the limit ({})",
                m.get("tpd").map(|t| fmt_si(*t, "s")).unwrap_or_else(|| "not measured".into()),
                m.get("vth").map(|v| format!("{v:.3} V")).unwrap_or_else(|| "not measured".into()),
                m.get("voh").map(|v| format!("{v:.3} V")).unwrap_or_else(|| "?".into()),
                m.get("vol").map(|v| format!("{v:.3} V")).unwrap_or_else(|| "?".into()),
                m.get("iq").map(|v| fmt_si(*v, "A")).unwrap_or_else(|| "not measured".into()),
                if m.get("od").copied().unwrap_or(0.0) > 0.5 { "open-drain / open-collector output" } else { "push-pull output" },
                if vn == 0.0 { format!("{vp}") } else { format!("{vp}/{vn}") },
                if m.get("od").copied().unwrap_or(0.0) > 0.5 { "; the live part sinks only, values also on a 10 kOhm pull-up" } else { "" },
                worst * 100.0,
                key
            );
            if worst > 1.0 {
                how.push_str(" Over the limit.");
            }
            return Ok(Some(record(job, fit, worst, how)));
        }
    }
    *why = Some("comparator-switch: no pin order switches cleanly at the reference on a 10 kOhm pull-up at 5 V, +-5 V, 12 V, 3.3 V or 1.8 V".into());
    Ok(None)
}

// ------------------------------------------------------------------------------------------------------ record

fn record(job: &EquivJob, fit: ic::Fit, worst: f64, long: String) -> EquivOut {
    let mut e = json!({ "type": fit.ty, "p": fit.params, "pins": fit.pinmap });
    if let Some(v) = &fit.variant {
        e["variant"] = json!(v);
    }
    let (how, detail) = fit_text(long);
    EquivOut {
        id: job.id.clone(),
        mpn: job.mpn.clone(),
        kind: job.kind.clone(),
        status: "fit".into(),
        family: "opamp".into(),
        equiv: Some(e),
        err: sig(worst),
        max: sig(fit.max_err),
        band: (0.0, 0.0),
        limit: 1.0,
        over_limit: worst > 1.0,
        how,
        detail,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn two_op_amps_in_one_model_are_both_live() {
        let (roles, second) = two_channels(&names("OUT1 IN-1 IN+1 VSS IN+2 IN-2 OUT2 VDD")).expect("two channels");
        assert_eq!(roles, ["out", "inn", "inp", "vn", "x", "x", "x", "vp"]);
        assert_eq!(second, [4, 5, 6, 7, 3]);
        assert_eq!(two_channels(&names("D1_IN+ D1_FB D2_FB D2_IN+ D1_OUT D2_OUT VCC VEE")).unwrap().1, [3, 2, 5, 6, 7]);
        assert!(two_channels(&names("1 2 3 4 5 6 7 8")).is_none() && two_channels(&names("IN+ IN- OUT VCC VEE")).is_none());
        let o = EquivOut { equiv: Some(json!({ "type": "opamp", "variant": "5pin", "p": { "iq": 2e-4 }, "pins": [2, 1, 0, 7, 3] })), ..Default::default() };
        let e = both_channels(o, &second).equiv.unwrap();
        assert_eq!((e["units"][0]["p"]["iq"].as_f64(), e["units"][1]["pins"][2].as_u64()), (Some(1e-4), Some(6)));
    }

    /// AD8003 as a follower: the crossing, the product and the margin were missing from the judged figures.
    #[test]
    fn a_crossing_above_1_ghz_is_judged() {
        let m: BTreeMap<String, f64> = [("gbw", 1.197e9), ("gbw_lf", 5.265e8), ("pm", 64.8), ("a0_db", 44.45), ("slew", 1.9e9), ("vos", 0.0), ("iq", 9.5e-3), ("vout_max", 3.6355), ("vout_min", -3.6228), ("headroom", 1.37)]
            .iter()
            .map(|(k, v)| (k.to_string(), *v))
            .collect();
        let f = ic::fit_opamp_at_fmax(&m, &["inp", "inn", "out", "vp", "vn"], 5.0, -5.0, 0.0, 2e-6, 1e3, sweep_end(1.197e9)).expect("a fit");
        assert!(["gbw", "gbw_lf", "pm_deg"].iter().all(|k| f.norm.contains_key(*k)), "{:?}", f.norm);
    }

    /// LT1398: the last pin turns the part on at the negative supply.
    #[test]
    fn a_free_pin_is_tried_on_both_supplies() {
        let r = control_levels(&["inp", "inn", "vp", "vn", "out", "x"]);
        assert_eq!(r, [vec!["inp", "inn", "vp", "vn", "out", "vn"], vec!["inp", "inn", "vp", "vn", "out", "vp"]]);
        // the supply pins of the record stay the part's own
        assert_eq!(control_levels(&["x", "inp", "inn", "vp", "vn", "out"]).len(), 0);
        assert!(control_levels(&["inp", "inn", "vp", "vn", "out"]).is_empty());
    }

    /// CLC404: the open loop read 554 MHz at -84 degrees. The resistor has to sit in the inverting pin's path, or a
    /// current-feedback amplifier never shows.
    #[test]
    fn the_resistor_sits_in_the_inverting_pins_path() {
        let roles = ["inp", "inn", "out", "vp", "vn"];
        let b = ic::resistor_in_loop(ic::opamp_benches_cm(&roles, 5.0, -5.0, 1e-3, 0.5, 0.0, 0.0, 100).remove(1));
        let nodes = b.els.iter().find_map(|e| if let El::Dut { nodes } = e { Some(nodes.clone()) } else { None }).unwrap();
        assert_eq!(nodes[1], "bsfb");
        assert!(b.els.iter().any(|e| matches!(e, El::R { a, b, r, .. } if a == "bsinn" && b == "bsfb" && *r == 1e3)));
        let on: Vec<_> = b.els.iter().filter(|e| format!("{e:?}").contains("bsfb")).collect();
        assert_eq!(on.len(), 2, "{on:?}");
    }

    #[test]
    fn compensation_pins_come_from_a_pin_order_line() {
        let h = vec!["* PINOUT ORDER +IN -IN CL OUT +V -V COMP COMP".to_string()];
        let c = compensation(&h, &names("1 2 3 33 4 5 6 7"), &["inp", "inn", "out", "x", "vp", "vn", "x", "x"]).expect("compensation pins");
        assert_eq!((c.a, c.b), (6, Some(7)));
        assert!(pinout_compensation(&h, &names("1 2 3 4 5")).is_none());
        let two = ["* PINOUT ORDER  +IN -IN OUT ILIM-10 ILIM-11 +VB -VB", "* PINOUT ORDER CONTINUED  COMP COMP +VS -VS"].map(String::from);
        assert_eq!(pinout_compensation(&two, &names("1 2 3 33 31 4 5 6 7 36 37")), Some((7, 8)));
    }

    #[test]
    fn the_lm301_family_takes_its_capacitor_between_pins_1_and_8() {
        let c = known_compensation("LM301AL", &names("3 2 7 4 6 1 8")).expect("compensation pins");
        assert_eq!((c.a, c.b, c.c), (5, Some(6), 30e-12));
        assert!(known_compensation("LM311", &names("3 2 7 4 6 1 8")).is_none());
    }

    #[test]
    fn compensation_pins_and_value_come_from_the_header() {
        // LM101A_LT: `* NODES 1 AND 8 = COMPENSATION PINS` over `.SUBCKT LM101A_LT 3 2 7 4 6 1 8`; `* USE C=30 PF`
        let pins = names("3 2 7 4 6 1 8");
        let header: Vec<String> = ["* NODES 1 AND 8 = COMPENSATION PINS", "* USE C=30 PF IN MAIN CIRCUIT (CA TO CB).", ".SUBCKT LM101A_LT 3 2 7 4 6 1 8"].iter().map(|s| s.to_string()).collect();
        let roles = ["inp", "inn", "vp", "vn", "out", "x", "x"];
        let c = compensation(&header, &pins, &roles).expect("compensation pins");
        assert_eq!((c.a, c.b), (5, Some(6)), "pins 1 (index 5) and 8 (index 6)");
        assert!((c.c - 30e-12).abs() < 1e-15, "{}", c.c);
        // the ladder style: compensation / \ on the last two pins, no value
        let pins7 = names("1 2 3 4 5 6 7");
        let header7: Vec<String> = ["* | | | | | compensation", "* | | | | | / \\", ".subckt LM208 1 2 3 4 5 6 7"].iter().map(|s| s.to_string()).collect();
        let roles7 = ["inp", "inn", "vp", "vn", "out", "x", "x"];
        let c = compensation(&header7, &pins7, &roles7).expect("two open pins");
        assert_eq!((c.a, c.b), (5, Some(6)));
        assert!((c.c - 30e-12).abs() < 1e-15, "default 30 pF: {}", c.c);
        // a header that never says compensation: none, whatever the open pins
        let plain: Vec<String> = ["* an op-amp", ".subckt A 1 2 3 4 5 6 7"].iter().map(|s| s.to_string()).collect();
        assert!(compensation(&plain, &pins7, &roles7).is_none());
        // a header value in nF
        let h: Vec<String> = ["* compensation pins 6 7", "* use C = 0.1 NF"].iter().map(|s| s.to_string()).collect();
        let c = compensation(&h, &pins7, &["inp", "inn", "vp", "vn", "out", "x", "x"]).expect("explicit pins");
        assert!((c.c - 100e-12).abs() < 1e-18, "{}", c.c);
    }

    #[test]
    fn follower_response_gives_bandwidth_and_phase_margin() {
        // H = 1 / (1 + j f / 1 MHz): -3 dB at 1 MHz and the loop gain T = H / (1-H) = 1 / (j f / 1 MHz) has 90 deg
        let mut x = vec![];
        let mut h = vec![];
        for k in 0..=60 {
            let f = 1e4 * 10f64.powf(k as f64 / 20.0);
            let w = f / 1e6;
            x.push(f);
            h.push((1.0 / (1.0 + w * w), -w / (1.0 + w * w)));
        }
        let p = Plot { x: x.clone(), v: std::collections::HashMap::new(), c: std::collections::HashMap::from([("v(bsout)".to_string(), h.clone()), ("v(bsinp)".to_string(), vec![(1.0, 0.0); h.len()])]), warnings: vec![] };
        let m = follower_measures(&p);
        let f3 = m["f3db"];
        assert!((f3 / 1e6 - 1.0).abs() < 0.08, "f3db {f3}");
        assert!((m["pm_cl"] - 90.0).abs() < 2.0, "pm {}", m["pm_cl"]);
        assert!(m["peak_db"].abs() < 0.01, "peak {}", m["peak_db"]);
        // a peaked second-order follower, H = 1 / (1 - w^2 + j w / Q) with Q = 2 (peaking about 6 dB, low margin): the
        // -3 dB point sits above w0 and the loop margin read there is small
        let mut h2 = vec![];
        for f in &x {
            let w = f / 1e6;
            let den = (1.0 - w * w, w / 2.0);
            let d2 = den.0 * den.0 + den.1 * den.1;
            h2.push((den.0 / d2, -den.1 / d2));
        }
        let p2 = Plot { x, v: std::collections::HashMap::new(), c: std::collections::HashMap::from([("v(bsout)".to_string(), h2), ("v(bsinp)".to_string(), vec![(1.0, 0.0); 61])]), warnings: vec![] };
        let m2 = follower_measures(&p2);
        assert!(m2["peak_db"] > 4.0 && m2["peak_db"] < 8.0, "peaking {}", m2["peak_db"]);
        assert!(m2["f3db"] / 1e6 > 1.2 && m2["f3db"] / 1e6 < 1.6, "f3db {}", m2["f3db"]);
        assert!(m2["pm_cl"] > 5.0 && m2["pm_cl"] < 45.0, "pm {}", m2["pm_cl"]);
    }

    /// End to end through ngspice: a voltage-feedback op-amp (GBW, PM, slew, offset, bias, Iq, swing), an externally
    /// compensated one whose header names the compensation pins, a closed-loop buffer (no inverting pin) and a
    /// comparator. Each model carries a dummy coupled inductor pair (`Kd Ld1 Ld2 0.5`, both windings grounded, no effect
    /// on the signal): the network family does not translate a coupling card, so in the full registry (network before
    /// opamp) these models reach the op-amp family instead of being caught as an element-for-element network.
    #[test]
    fn family_fits_an_opamp_a_compensated_one_a_buffer_and_a_comparator() {
        bs_ngspice::require_ngspice!();
        let dir = std::env::temp_dir().join(format!("bs-opamp-family-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("oa.lib");
        let text = "* op-amp family test models
.SUBCKT OA INP INN OUT VP VN
Rinp INP 0 1e9
Rinn INN 0 1e9
Ibp INP 0 100n
Ibn INN 0 100n
Vos INP inx 1m
E1 n1 0 inx INN 100000
R1 n1 n2 1
C1 n2 0 3.183e-3
E2 n3 0 n2 0 1
R2 n3 n4 1
C2 n4 0 1.838e-8
E3 n5 0 n4 0 1
Eout n5o 0 VALUE = {4.2*tanh(V(n5)/4.2)}
Rout n5o OUT 50
Iq VP VN 1m
Ld1 nd1 0 1u
Ld2 nd2 0 1u
Kd Ld1 Ld2 0.5
.ENDS OA
* connections: non-inverting input
* | inverting input
* | | positive power supply
* | | | negative power supply
* | | | | output
* | | | | | compensation
* | | | | | / \\
* USE C=30 PF IN MAIN CIRCUIT (CA TO CB).
.SUBCKT OAEXT 1 2 3 4 5 6 7
Rinp 1 0 1e9
Rinn 2 0 1e9
E1 n1 0 1 2 10
Vc 7 0 DC 0
G2 0 6 n1 0 1.88e-5
R3 6 0 1e9
Cint 6 0 1e-18
E4 n4 0 6 0 1
Eout n4o 0 VALUE = {4.8*tanh(V(n4)/4.8)}
Rout n4o 5 50
Iq 3 4 1m
Ld1 nd1 0 1u
Ld2 nd2 0 1u
Kd Ld1 Ld2 0.5
.ENDS OAEXT
* connections: input
* | ground
* | | output
* | | | positive power supply
* | | | | negative power supply
.SUBCKT BUF IN COM OUT VP VN
Rin IN 0 1e9
E1 n1 0 IN 0 1
R1 n1 n2 1
C1 n2 0 1e-6
Eout n1o 0 VALUE = {4.5*tanh(V(n2)/4.5)}
Rout n1o OUT 50
Iq VP VN 1m
Ld1 nd1 0 1u
Ld2 nd2 0 1u
Kd Ld1 Ld2 0.5
.ENDS BUF
.SUBCKT CMP INP INN OUT VP VN
Rinp INP 0 1e9
Rinn INN 0 1e9
E1 d 0 INP INN 1e5
R1 d d2 1k
C1 d2 0 100p
Eout nco 0 VALUE = {5*(0.5+0.5*tanh(V(d2)*1000))}
Rout nco OUT 50
Iq VP VN 300u
Ld1 nd1 0 1u
Ld2 nd2 0 1u
Kd Ld1 Ld2 0.5
.ENDS CMP
";
        std::fs::write(&file, text).unwrap();
        let line_of = |name: &str| text.lines().position(|l| l.starts_with(&format!(".SUBCKT {name} "))).map(|i| i + 1).unwrap_or(0);
        let mut w = crate::equiv::EquivWorker::new(vec![]);
        let job = |name: &str, kind: &str| EquivJob { id: name.into(), mpn: name.into(), kind: kind.into(), path: file.clone(), line: line_of(name), native_only: false, mode: "multi".into() };
        // 1. the voltage-feedback op-amp: 65 Hz dominant pole and 8.7 MHz second pole -> GBW ~ 6.5 MHz, PM ~ 60 deg
        let o = w.run(&job("OA", "opamp"));
        eprintln!("OA: status={} err={} how={}", o.status, o.err, o.how);
        assert_eq!(o.status, "fit", "{} {}", o.reason, o.how);
        let e = o.equiv.as_ref().unwrap();
        assert_eq!(e["type"], json!("opamp"));
        assert_eq!(e["pins"], json!([0, 1, 2, 3, 4]));
        assert!(o.err < 1.0, "over the limit: {} ({})", o.err, o.how);
        let p = &e["p"];
        assert!(p["gbw"].as_f64().unwrap() > 1e6 && p["gbw"].as_f64().unwrap() < 3e7, "{p}");
        assert!(p["slew"].as_f64().unwrap() > 0.5e6, "{p}");
        assert!((p["vos"].as_f64().unwrap() + 1e-3).abs() < 0.5e-3, "vos {}", p["vos"]);
        assert!((p["ib"].as_f64().unwrap() - 1e-7).abs() < 8e-8, "ib {}", p["ib"]);
        assert!((p["iq"].as_f64().unwrap() - 1e-3).abs() / 1e-3 < 0.2, "iq {}", p["iq"]);
        // 2. the externally compensated amplifier: pins 6 and 7 are the compensation pins, 30 pF from the header
        let o = w.run(&job("OAEXT", "opamp"));
        eprintln!("OAEXT: status={} err={} how={}", o.status, o.err, o.how);
        assert_eq!(o.status, "fit", "{} {}", o.reason, o.how);
        assert!(o.detail.contains("externally compensated"), "{}", o.detail);
        assert!(o.detail.contains("30 pF"), "{}", o.detail);
        assert!(crate::equiv_multi::how_problems(&o.how).is_empty(), "{}: {:?}", o.how, crate::equiv_multi::how_problems(&o.how));
        assert!(o.err < 1.0, "over the limit: {} ({})", o.err, o.how);
        let p = o.equiv.as_ref().unwrap()["p"].clone();
        assert!(p["gbw"].as_f64().unwrap() > 0.5e6 && p["gbw"].as_f64().unwrap() < 3e6, "compensated GBW {}", p["gbw"]);
        // 3. the closed-loop buffer: no inverting pin; the engine inverting pin maps onto the output pin
        let o = w.run(&job("BUF", "opamp"));
        eprintln!("BUF: status={} err={} how={}", o.status, o.err, o.how);
        assert_eq!(o.status, "fit", "{} {}", o.reason, o.how);
        let e = o.equiv.as_ref().unwrap();
        assert_eq!(e["pins"], json!([0, 2, 2, 3, 4]), "{e}");
        assert!(o.detail.contains("closed-loop buffer"), "{}", o.detail);
        assert!(crate::equiv_multi::how_problems(&o.how).is_empty(), "{}: {:?}", o.how, crate::equiv_multi::how_problems(&o.how));
        assert!(o.err < 1.0, "over the limit: {} ({})", o.err, o.how);
        // 4. the comparator: ~70 ns delay, rail-to-rail push-pull output, 300 uA supply current
        let o = w.run(&job("CMP", "comparator"));
        eprintln!("CMP: status={} err={} how={}", o.status, o.err, o.how);
        assert_eq!(o.status, "fit", "{} {}", o.reason, o.how);
        let e = o.equiv.as_ref().unwrap();
        assert_eq!(e["type"], json!("comparator"));
        assert_eq!(e["pins"], json!([0, 1, 2, 3, 4]), "{e}");
        let p = &e["p"];
        // the engine's edge runs over `tpd` from the input crossing: the 50 % -> 50 % bench delay is tpd / 2 (the
        // same convention as the device-class comparator fit)
        assert!((p["tpd"].as_f64().unwrap() / 2.0 / 70e-9 - 1.0).abs() < 0.25, "tpd {}", p["tpd"]);
        assert!((p["iq"].as_f64().unwrap() - 300e-6).abs() / 300e-6 < 0.2, "iq {}", p["iq"]);
        assert_eq!(p["opendrain"], json!(0.0), "{p}");
        assert!(o.err < 1.0, "over the limit: {} ({})", o.err, o.how);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn long_fit_sentences_give_short_user_text_and_long_detail() {
        let long = [
            "op-amp: GBW 64.3 MHz, PM 93 deg, slew 34.3 MV/s, Aol 99.8 dB, Vos 919 µV, Ib 267 µA, Iq 596 µA, CMRR 67 dB, PSRR 58 dB, Isc 42.1 mA, swing 2.23 / -5.01 V at 5 V; fitted to the vendor model's benches; worst error 69 % of the limit (iq)",
            "op-amp stand-in for a closed-loop buffer, fitted to the follower response: loop crossover 14.6 MHz (GBW limit), phase margin 6 deg there (from T = H / (1 - H)); closed-loop -3 dB not measured; slew 1 V/s, Vos -2.9 mV, Ib 2.13 µA, Iq 5.52 mA, PSRR 67 dB, Isc 99.8 mA, swing 3.20 / -3.20 V at 5 V; worst error 15 % of the limit (pm_deg)",
            "op-amp stand-in for a current-feedback amplifier, fitted to the follower response (read with Rf 1 kOhm in the feedback path): loop crossover 37.7 GHz (GBW limit), phase margin -17 deg there (from T = H / (1 - H)); closed-loop -3 dB 50.1 GHz; slew 2 GV/s, Vos -99.9 µV, Ib 6 pA, Iq 5.91 µA, PSRR not measured, Isc 148 mA, swing 0.00 / -5.03 V at 5 V; worst error 12 % of the limit (swing)",
            "comparator: delay 1.208 ns, threshold 2.000 V, output high 4.960 V, output low -4.230 V, supply current 1.2 mA, push-pull output, 5 V pull-up (10 kOhm, 5 V); fitted to the vendor model's benches; worst error 3 % of the limit (vth)",
            "comparator: delay 189 ns, threshold 10.000 mV, output high 4.900 V, output low 0.100 V, supply current 300 µA, open-drain / open-collector output, 5 V pull-up (10 kOhm, 5 V); the live part sinks only, values also on a 10 kOhm pull-up; fitted to the vendor model's benches; worst error 34 % of the limit (tpd). Over the limit.",
        ];
        let want = [
            "Measured on the vendor model. GBW 64.3 MHz, phase margin 93 deg, slew 34.3 MV/s, open-loop gain 99.8 dB, offset 919 uV.",
            "Fitted to the follower response. Loop crossover 14.6 MHz, phase margin 6 deg, slew 1 V/s, offset -2.9 mV, input bias current 2.13 uA.",
            "Fitted to the follower response. Loop crossover 37.7 GHz, phase margin -17 deg, closed-loop -3 dB 50.1 GHz, slew 2 GV/s, offset -99.9 uV.",
            "Measured on the vendor model. Delay 1.208 ns, threshold 2.000 V, output high 4.960 V, output low -4.230 V, supply current 1.2 mA.",
            "Measured on the vendor model. Delay 189 ns, threshold 10.000 mV, output high 4.900 V, output low 0.100 V, supply current 300 uA.",
        ];
        for (l, w) in long.iter().zip(&want) {
            let (how, detail) = fit_text(l.to_string());
            assert_eq!(&how, w, "short text");
            assert_eq!(&detail, l, "the long sentence is the detail");
            assert!(how.chars().count() <= 240, "{} chars: {how}", how.chars().count());
            assert!(crate::equiv_multi::how_problems(&how).is_empty(), "{how}: {:?}", crate::equiv_multi::how_problems(&how));
        }
        // a text that is not a fit sentence is left alone
        let (how, detail) = fit_text("plain text".into());
        assert_eq!((how.as_str(), detail.as_str()), ("plain text", "plain text"));
    }

    #[test]
    fn headline_figures_outside_the_part_class_are_rejected() {
        let class = class_violation;
        // K140UD5 / K140UD7A read as voltage-feedback buffers at 35.1 / 10.1 GHz; TSX3XX as a current-feedback
        // amplifier at 37.7 GHz; AD8022_AD at a 1 V/s slew; PA69/78/79/86 at a -67.7 mV offset: all outside
        for (g, s, v) in [
            (35.1e9, Some(2.0e9), Some(450e-6)),
            (10.1e9, Some(2.0e9), Some(174e-6)),
            (37.7e9, Some(2.0e9), Some(-99.9e-6)),
        ] {
            let w = class(g, s, v).expect("GBW outside the class");
            assert!(w.contains("figures outside the part class"), "{w}");
        }
        let w = class(14.6e6, Some(1.0), Some(-2.9e-3)).expect("slew outside the class");
        assert!(w.contains("figures outside the part class"), "{w}");
        let w = class(1.0e6, Some(1.0e6), Some(-67.7e-3)).expect("offset outside the class");
        assert!(w.contains("figures outside the part class"), "{w}");
        // a real fit stays inside: a 10 MHz, 5 V/us, 1 mV voltage-feedback op-amp; a 1 GHz current-feedback one
        assert_eq!(class(10e6, Some(5e6), Some(1e-3)).as_deref(), None);
        assert_eq!(class(1e9, Some(2e8), Some(2e-3)).as_deref(), None);
        assert_eq!(class(2e9, Some(1e3 + 1.0), Some(50e-3 - 1e-9)).as_deref(), None);
        // a decompensated amplifier's product: MAX4305
        assert_eq!(class(3.39e9, Some(1.4e9), Some(1e-3)).as_deref(), None);
        // not measured figures are not judged
        assert_eq!(class(10e6, None, None).as_deref(), None);
    }

    #[test]
    fn a_header_pin_order_the_fit_did_not_use_is_not_recognised() {
        // LM124/TEMP: the CONNECTIONS block names 1 non-inv, 2 inv, 3A V+, 4A V-, 5 out, 100 gnd; the family read
        // 3A as the output and 4A / 5 as the supplies: a wrong pin map is none, not a fit
        let header: Vec<String> = [
            "* CONNECTIONS: NON-INVERTING INPUT",
            "* | INVERTING INPUT",
            "* | | POSITIVE POWER SUPPLY",
            "* | | | NEGATIVE POWER SUPPLY",
            "* | | | | OUTPUT",
            "* | | | | | GND(REFERENCE)",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let pins: Vec<String> = ["1", "2", "3A", "4A", "5", "100"].iter().map(|s| s.to_string()).collect();
        let stated = ic::stated_pin_roles(&header, &pins, Class::Opamp).expect("the header states the roles");
        assert_eq!(stated, vec!["inp", "inn", "vp", "vn", "out", "gnd"]);
        let wrong = ["inp", "inn", "out", "vp", "vn", "x"];
        assert!(!roles_agree(&stated, &wrong));
        let mut why = None;
        assert!(!pins_recognised(&header, &pins, &wrong, &mut why));
        let why = why.unwrap_or_default();
        assert!(why.contains("pins not recognised"), "{why}");
        // the stated order itself is recognised
        assert!(pins_recognised(&header, &pins, &stated, &mut None));
        // a header that names no roles leaves the pins to the bench search
        assert_eq!(ic::stated_pin_roles(&[], &pins, Class::Opamp), None);
        assert!(pins_recognised(&[], &pins, &wrong, &mut None));
    }

    #[test]
    fn single_supply_parts_are_benched_inside_their_range() {
        let o = ic::opamp_supply_order("MCP6141", &[]);
        assert_eq!(o[0], (5.0, 0.0), "MCP6141 benches at 5 V single first: {o:?}");
        assert_eq!(o.len(), 6);
        assert!(o[1..].contains(&(5.0, -5.0)));
        assert_eq!(ic::opamp_supply_order("LT1723", &[])[0], (5.0, 0.0), "LT1723 benches at 5 V single first");
        // a split-supply part keeps the device-class order
        let o = ic::opamp_supply_order("LM358", &[]);
        assert_eq!(o[0], (5.0, -5.0));
        // a header rating below 10 V moves the single 5 V bench first
        let h = vec!["* 5.5Vmax single supply".to_string()];
        assert_eq!(ic::opamp_supply_order("XYZ1", &h)[0], (5.0, 0.0));
        let h = vec!["* Supply Voltage +-15 V".to_string()];
        assert_eq!(ic::opamp_supply_order("XYZ2", &h)[0], (5.0, -5.0));
    }

    /// Rebuild the text of stored records with the code above (no bench run): every op-amp fit record's old long
    /// `how` becomes the short `how` and the long `detail`. Run with `BSPICE_RETEXT=<records.jsonl>` and
    /// `BSPICE_RETEXT_OUT=<out.jsonl>`; without them the test returns.
    #[test]
    fn stored_record_text_rebuilds_to_the_short_user_text() {
        let Ok(input) = std::env::var("BSPICE_RETEXT") else { return };
        let out = std::env::var("BSPICE_RETEXT_OUT").unwrap_or_default();
        let mut n = 0usize;
        let mut rebuilt = String::new();
        for line in std::fs::read_to_string(&input).unwrap().lines().filter(|l| !l.trim().is_empty()) {
            let mut rec: serde_json::Value = serde_json::from_str(line).unwrap();
            let old = rec.get("how").and_then(|h| h.as_str()).unwrap_or("").to_string();
            if rec.get("family").and_then(|f| f.as_str()) == Some("opamp") && !old.is_empty() {
                let (how, detail) = fit_text(old.clone());
                let problems = crate::equiv_multi::how_problems(&how);
                assert!(problems.is_empty(), "{}: {how:?} {problems:?}", rec["mpn"]);
                assert!(how.chars().count() <= crate::equiv_multi::HOW_MAX, "{}: {how}", rec["mpn"]);
                assert_eq!(detail, old);
                rec["how"] = json!(how);
                rec["detail"] = json!(detail);
                n += 1;
            }
            rebuilt.push_str(&serde_json::to_string(&rec).unwrap());
            rebuilt.push('\n');
        }
        if !out.is_empty() {
            std::fs::write(&out, rebuilt).unwrap();
        }
        eprintln!("rebuilt {n} op-amp fit texts from {input}");
        assert!(n > 0);
    }
}
