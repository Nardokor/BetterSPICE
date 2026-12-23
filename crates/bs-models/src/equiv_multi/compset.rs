//! Comparators that one engine comparator cannot stand for (`compset`): a threshold inside the part (MAX9645, TLV6710),
//! two outputs (LT1394, TLV3604) or both.
//!
//! Every input is swept with the others held at mid-supply, and every output that switches is noted with its threshold and
//! its sense. The live record is one engine comparator per output, on the same inputs, with a voltage source for a
//! threshold inside the part. Levels, delay and supply current are measured on a 10 kohm pull-up, and the record runs
//! the same benches in the live engine.
//!
//! A threshold that moves with the supply is no fixed reference: the family leaves that part.
//!
//! Limits: threshold 20 mV or 2 % of a reference inside the part (100 mV for a pair of inputs), output levels 5 % of the
//! supply, delay 25 %, supply current 20 %.

use crate::bench::{Ana, Bench, El, Src};
use crate::equiv::{EquivJob, EquivOut};
use crate::ic;
use crate::ng::{NgFail, Plot};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::Duration;

use super::family::Family;
use super::gainamp::{at_center, sig6, Dut};
use super::opamp::{fmt_si, sig, worst_key};
use super::{HowText, PinRig};

pub struct CompSetFamily;

const RPU: f64 = 10e3;
/// Sweep points across the supply.
const STEPS: f64 = 400.0;

impl Family for CompSetFamily {
    fn name(&self) -> &'static str {
        "compset"
    }

    fn applies(&self, job: &EquivJob, pins: &[String]) -> bool {
        (job.kind == "comparator" || job.mode == "comparator") && roles_of(pins).is_some()
    }

    fn fit(&self, job: &EquivJob, rig: &mut PinRig, pins: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
        let saved = rig.timeout;
        rig.timeout = saved.min(Duration::from_secs(20));
        let r = fit(job, rig, pins, why);
        rig.timeout = saved;
        match r {
            Err(e) if e.fatal || e.kind == "timeout" => {
                *why = Some(format!("compset-bench: {}", e.message.chars().take(140).collect::<String>()));
                Ok(None)
            }
            other => other,
        }
    }

    fn yields_to_network(&self) -> bool {
        true
    }
}

/// Pin roles by name: `in` (an input), `out`, `vp`, `vn`, `lo` (a latch or shutdown pin, held low), `hi` (an enable, held
/// high), `x`. `None` when the names give no input, output and supplies.
fn roles_of(pins: &[String]) -> Option<Vec<&'static str>> {
    let r: Vec<&'static str> = pins
        .iter()
        .map(|p| {
            let k = p.to_ascii_lowercase();
            let k = k.trim_start_matches('v');
            if k.starts_with("in") || k.starts_with("+in") || k.starts_with("-in") {
                "in"
            } else if k.starts_with("out") || k.starts_with('q') {
                "out"
            } else if matches!(k, "cc" | "dd" | "cci" | "cco" | "+" | "s") || p.eq_ignore_ascii_case("vs+") {
                "vp"
            } else if matches!(k, "ee" | "ss" | "gnd" | "-") {
                "vn"
            } else if k.starts_with("le") || k.starts_with("latch") || k.starts_with("shdn") || k == "sd" {
                "lo"
            } else if k.starts_with("en") {
                "hi"
            } else if k == "ref" {
                // MAX9060: the reference pin supplies the part
                "vp"
            } else {
                "x"
            }
        })
        .collect();
    (["in", "out", "vp", "vn"].iter().all(|w| r.contains(w)) && !r.contains(&"x")).then_some(r)
}

/// One output: the input that raises it, the input that lowers it, and its threshold when only one input moves it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Gate {
    up: Option<usize>,
    down: Option<usize>,
    vth: f64,
}

/// What an output reads: threshold, levels and delay.
#[derive(Clone, Copy, Debug, Default)]
struct Level {
    vth: f64,
    hyst: f64,
    hi: f64,
    lo: f64,
    tpd: Option<f64>,
    /// The output follows a pull-up above the supply: open drain.
    od: bool,
}

struct Part {
    roles: Vec<&'static str>,
    vp: f64,
}

impl Part {
    fn all(&self, r: &str) -> Vec<usize> {
        (0..self.roles.len()).filter(|&i| self.roles[i] == r).collect()
    }
    /// Input `k` on `src`, the other inputs at `rest`, every output on a pull-up to `vpu`.
    fn bench(&self, name: &str, k: usize, src: Src, rest: f64, vpu: f64, ana: Ana) -> Bench {
        let v = |name: String, p: &str, src: Src| El::V { name, p: p.into(), n: "0".into(), src };
        let mut els = vec![v("VP".into(), "bsvp", Src::Dc(self.vp)), v("VPU".into(), "bsvpu", Src::Dc(vpu))];
        let mut nodes = vec![];
        for (i, r) in self.roles.iter().enumerate() {
            nodes.push(match *r {
                "in" => {
                    let n = format!("bsin{i}");
                    els.push(if i == k { v("VIN".into(), &n, src.clone()) } else { v(format!("VIN{i}"), &n, Src::Dc(rest)) });
                    n
                }
                "out" => {
                    let n = format!("bsout{i}");
                    els.push(El::R { name: format!("RPU{i}"), a: "bsvpu".into(), b: n.clone(), r: RPU });
                    n
                }
                "vp" | "hi" => "bsvp".into(),
                _ => "0".into(),
            });
        }
        els.push(El::Dut { nodes });
        Bench { name: name.into(), els, ana, reltol: 1e-3 }
    }
}

/// The one crossing of `y` through the middle of its swing: (place, rising). `None` for no switch or several.
fn switch(x: &[f64], y: &[f64], least: f64) -> Option<(f64, bool)> {
    let (lo, hi) = y.iter().fold((f64::MAX, f64::MIN), |(l, h), v| (l.min(*v), h.max(*v)));
    if !(hi - lo).is_finite() || hi - lo < least {
        return None;
    }
    let m = 0.5 * (lo + hi);
    let c: Vec<usize> = (1..y.len()).filter(|&i| (y[i - 1] < m) != (y[i] < m)).collect();
    let [i] = c[..] else { return None };
    let t = (m - y[i - 1]) / (y[i] - y[i - 1]);
    Some((x[i - 1] + t * (x[i] - x[i - 1]), y[i] > y[i - 1]))
}

/// The outputs and what switches them: every input swept over the supply with the others at mid-supply.
fn gates(dut: &mut Dut, a: &Part) -> Result<BTreeMap<usize, Gate>, NgFail> {
    let mut g: BTreeMap<usize, Gate> = BTreeMap::new();
    for k in a.all("in") {
        let b = a.bench("gate", k, Src::Dc(0.0), 0.5 * a.vp, a.vp, Ana::Dc { src: "VIN".into(), start: 0.0, stop: a.vp, step: a.vp / STEPS });
        let Some(p) = dut.run(&b)? else { continue };
        for o in a.all("out") {
            let Some((vth, rising)) = p.get(&format!("v(bsout{o})")).and_then(|y| switch(&p.x, y, 0.2)) else { continue };
            let e = g.entry(o).or_insert(Gate { up: None, down: None, vth });
            *(if rising { &mut e.up } else { &mut e.down }) = Some(k);
            e.vth = vth;
        }
    }
    Ok(g)
}

/// Levels, threshold, hysteresis and delay of output `o`.
fn level(dut: &mut Dut, a: &Part, o: usize, g: &Gate) -> Result<Option<Level>, NgFail> {
    let Some(k) = g.up.or(g.down) else { return Ok(None) };
    let rest = 0.5 * a.vp;
    let span = (0.1 * a.vp).min(0.8 * g.vth).max(0.05);
    let (v1, v2) = (g.vth - span, g.vth + span);
    let node = format!("v(bsout{o})");
    let mut at = [0.0; 2];
    let mut l = Level::default();
    for (i, (s, e)) in [(v1, v2), (v2, v1)].into_iter().enumerate() {
        let b = a.bench("threshold", k, Src::Dc(s), rest, a.vp, Ana::Dc { src: "VIN".into(), start: s, stop: e, step: (e - s) / STEPS });
        let Some(p) = dut.run(&b)? else { return Ok(None) };
        let Some(y) = p.get(&node) else { return Ok(None) };
        let Some((t, _)) = switch(&p.x, y, 0.05) else { return Ok(None) };
        at[i] = t;
        if i == 0 {
            let (a, b) = (y[0], y[y.len() - 1]);
            (l.lo, l.hi) = (a.min(b), a.max(b));
        }
    }
    (l.vth, l.hyst) = (0.5 * (at[0] + at[1]), (at[0] - at[1]).abs());
    // the high state against a pull-up 2 V above the supply
    let high_in = if g.up.is_some() { v2 } else { v1 };
    let b = a.bench("open", k, Src::Dc(high_in), rest, a.vp + 2.0, Ana::Dc { src: "VIN".into(), start: high_in, stop: high_in + 1e-3, step: 5e-4 });
    l.od = dut.run(&b)?.and_then(|p| p.get(&node).map(|y| y[0])).is_some_and(|v| v > a.vp + 1.0);
    // the falling edge: the pull-up plays no part in it
    let (from, to) = if g.up.is_some() { (v2, v1) } else { (v1, v2) };
    for t in [200e-9, 5e-6, 200e-6] {
        let src = Src::Pulse { v1: from, v2: to, td: 0.1 * t, tr: 1e-3 * t, pw: 10.0 * t, per: 40.0 * t };
        let Some(p) = dut.run(&a.bench("delay", k, src, rest, a.vp, Ana::Tran { step: t / 1000.0, stop: t }))? else { break };
        if let Some((x, _)) = p.get(&node).and_then(|y| switch(&p.x, y, 0.5 * (l.hi - l.lo))) {
            // from the input's own crossing, in the middle of its edge
            l.tpd = Some(x - 0.1005 * t).filter(|d| *d > 0.0);
            if l.tpd.is_some_and(|d| d > 0.01 * t) {
                break;
            }
        }
    }
    Ok(Some(l))
}

fn supply_current(dut: &mut Dut, a: &Part) -> Result<Option<f64>, NgFail> {
    // the pull-ups hang on their own source; a push-pull output high draws nothing
    let k = a.all("in")[0];
    let b = a.bench("supply", k, Src::Dc(0.0), 0.0, a.vp, Ana::Dc { src: "VIN".into(), start: 0.0, stop: 0.02, step: 0.005 });
    Ok(dut.run(&b)?.and_then(|p: Plot| at_center(&p, "i(vp)")).map(f64::abs))
}

/// The engine comparator of each output, corrected with `k` = its (delay, offset) so far.
fn record(a: &Part, g: &BTreeMap<usize, Gate>, l: &BTreeMap<usize, Level>, iq: f64, knob: &BTreeMap<usize, (f64, f64)>) -> Value {
    let n = a.roles.len();
    let refs = g.values().filter(|g| g.up.is_none() || g.down.is_none()).count();
    let gnd = n + refs;
    let (vp, vn) = (a.all("vp"), a.all("vn")[0]);
    // the output supply is the last one (VCCI, VCCO)
    let vout = vp[vp.len() - 1];
    let mut units = vec![];
    let mut inner = n;
    for (i, (o, q)) in g.iter().enumerate() {
        let v = &l[o];
        let (tpd, off) = knob[o];
        let mut p = json!({ "tpd": sig(tpd), "hyst": sig(v.hyst), "iq": if i == 0 { sig(iq) } else { 0.0 } });
        let mut up = q.up;
        let mut down = q.down;
        if up.is_none() || down.is_none() {
            units.push(json!({ "type": "vdc", "p": { "v": sig6(v.vth + off) }, "pins": [inner, gnd] }));
            if up.is_none() { up = Some(inner) } else { down = Some(inner) }
            inner += 1;
        } else {
            let s = if q.up.is_some() { 1.0 } else { -1.0 };
            p["vos"] = json!(sig(-s * (v.vth + off - 0.5 * a.vp)));
        }
        if v.od {
            p["opendrain"] = json!(1);
            p["rout"] = json!(sig((RPU * v.lo.max(1e-4) / (a.vp - v.lo).max(0.1)).max(1e-3)));
        } else {
            p["voh_drop"] = json!(sig((a.vp - v.hi).max(0.0)));
            p["vol"] = json!(sig(v.lo));
        }
        units.push(json!({ "type": "comparator", "p": p, "pins": [up, down, o, vout, vn] }));
    }
    json!({ "type": "multi", "nodes": refs, "p": {}, "units": units })
}

fn norms(a: &Part, g: &BTreeMap<usize, Gate>, o: &BTreeMap<usize, Level>, m: &BTreeMap<usize, Level>, iq: (Option<f64>, Option<f64>)) -> BTreeMap<String, f64> {
    let mut e: BTreeMap<String, f64> = BTreeMap::new();
    let mut put = |k: &str, x: f64| {
        let v = e.entry(k.to_string()).or_insert(0.0);
        *v = v.max(if x.is_finite() { x } else { 99.0 });
    };
    for (k, m) in m {
        let Some(o) = o.get(k) else {
            put("output", 99.0);
            continue;
        };
        let pair = g[k].up.is_some() && g[k].down.is_some();
        put("threshold", (o.vth - m.vth).abs() / if pair { 0.1 } else { (0.02 * m.vth).max(0.02) });
        put("high level", (o.hi - m.hi).abs() / (0.05 * a.vp));
        put("low level", (o.lo - m.lo).abs() / (0.05 * a.vp));
        if let Some(t) = m.tpd {
            put("delay", o.tpd.map_or(99.0, |x| (x / t - 1.0).abs() / 0.25));
        }
    }
    if let (Some(x), Some(y)) = iq {
        put("supply current", (x - y).abs() / (0.2 * y).max(1e-6));
    }
    e
}

fn fit(job: &EquivJob, rig: &mut PinRig, pins: &[String], why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
    let Some(roles) = roles_of(pins) else { return Ok(None) };
    let mut found = None;
    for vp in [3.3, 5.0, 2.5, 1.8, 12.0] {
        let a = Part { roles: roles.clone(), vp };
        let g = gates(&mut Dut::Vendor(rig), &a)?;
        ic::opamp_debug(&format!("compset {}: {vp} V: {g:?}", job.mpn));
        if g.len() == a.all("out").len() {
            found = Some((a, g));
            break;
        }
    }
    let Some((a, g)) = found else {
        *why = Some("compset-switch: not every output switches once over the input range at 1.8 to 12 V; no comparator stand-in".into());
        return Ok(None);
    };
    // a reference inside the part stays put when the supply moves
    if g.values().any(|g| g.up.is_none() || g.down.is_none()) {
        let b = Part { roles, vp: 1.15 * a.vp };
        let h = gates(&mut Dut::Vendor(rig), &b)?;
        for (o, x) in g.iter().filter(|(_, x)| x.up.is_none() || x.down.is_none()) {
            let moved = h.get(o).map_or(f64::MAX, |y| (y.vth - x.vth).abs());
            if moved > 0.02 * x.vth + 2.0 * b.vp / STEPS {
                *why = Some("compset-reference: the threshold moves with the supply; no comparator stand-in".into());
                return Ok(None);
            }
        }
    }
    let levels = |dut: &mut Dut| -> Result<Option<BTreeMap<usize, Level>>, NgFail> {
        let mut l = BTreeMap::new();
        for (o, x) in &g {
            let Some(v) = level(dut, &a, *o, x)? else { return Ok(None) };
            l.insert(*o, v);
        }
        Ok(Some(l))
    };
    let Some(m) = levels(&mut Dut::Vendor(rig))? else {
        *why = Some("compset-level: an output does not switch both ways around its threshold".into());
        return Ok(None);
    };
    let iq = supply_current(&mut Dut::Vendor(rig), &a)?;
    ic::opamp_debug(&format!("compset {}: {m:?} supply current {iq:?}", job.mpn));
    let mut knob: BTreeMap<usize, (f64, f64)> = m.iter().map(|(o, l)| (*o, (2.0 * l.tpd.unwrap_or(1e-7), 0.0))).collect();
    let mut best: Option<(f64, BTreeMap<String, f64>, Value)> = None;
    for _ in 0..4 {
        let eq = record(&a, &g, &m, iq.unwrap_or(1e-4), &knob);
        let Some(o) = levels(&mut Dut::Record(&eq))? else {
            ic::opamp_debug(&format!("compset {}: the record does not switch: {eq}", job.mpn));
            break;
        };
        let e = norms(&a, &g, &o, &m, (supply_current(&mut Dut::Record(&eq), &a)?, iq));
        let score: f64 = e.values().map(|x| x * x).sum();
        ic::opamp_debug(&format!("compset {}: {knob:?} {e:?}", job.mpn));
        if best.as_ref().map_or(true, |b| score < b.0) {
            best = Some((score, e, eq));
        }
        for (k, v) in &mut knob {
            if let (Some(x), Some(y)) = (o[k].tpd, m[k].tpd) {
                v.0 *= (y / x).clamp(0.2, 5.0);
            }
            v.1 += m[k].vth - o[k].vth;
        }
    }
    let Some((_, e, eq)) = best else {
        *why = Some("compset-live: the live engine does not switch on the record".into());
        return Ok(None);
    };
    let (key, worst) = worst_key(&e);
    let mut t = HowText::new("Measured on the vendor model");
    for (i, (o, l)) in m.iter().enumerate() {
        let one = m.len() == 1;
        if g[o].up.is_none() || g[o].down.is_none() {
            t.figure(if one { format!("threshold {:.3} V", l.vth) } else { format!("threshold {} {:.3} V", i + 1, l.vth) });
        }
        if let (0, Some(d)) = (i, l.tpd) {
            t.figure(format!("delay {}", fmt_si(d, "s")));
        }
    }
    if let Some(i) = iq {
        t.figure(format!("supply current {}", fmt_si(i, "A")));
    }
    let detail = format!("comparator set at {} V, pins {:?}, {g:?}: {}; worst error {:.0} % of the limit ({key})", a.vp, a.roles, e.iter().map(|(k, v)| format!("{k} {:.0} %", v * 100.0)).collect::<Vec<_>>().join(", "), worst * 100.0);
    Ok(Some(EquivOut {
        id: job.id.clone(),
        mpn: job.mpn.clone(),
        kind: job.kind.clone(),
        status: "fit".into(),
        family: "compset".into(),
        equiv: Some(eq),
        err: sig(worst),
        max: sig(worst),
        limit: 1.0,
        over_limit: worst > 1.0,
        how: t.how(),
        detail,
        ..Default::default()
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn pins_are_read_by_name() {
        assert_eq!(roles_of(&names("INA+ INB- VDD GND OUTA OUTB")).unwrap(), ["in", "in", "vp", "vn", "out", "out"]);
        assert_eq!(roles_of(&names("VCC GND GND IN OUT")).unwrap(), ["vp", "vn", "vn", "in", "out"]);
        assert_eq!(roles_of(&names("IN+ IN- LEHY SHDN VCCI VCCO VEE OUT+ OUT-")).unwrap(), ["in", "in", "lo", "lo", "vp", "vp", "vn", "out", "out"]);
        assert!(roles_of(&names("1 2 3 4 5")).is_none());
    }

    #[test]
    fn a_window_part_keeps_both_thresholds_and_its_open_drains() {
        // TLV6710: OUTA falls when INA+ is under 400 mV, OUTB when INB- is over it
        let a = Part { roles: roles_of(&names("INA+ INB- VDD GND OUTA OUTB")).unwrap(), vp: 3.3 };
        let g: BTreeMap<usize, Gate> = [(4, Gate { up: Some(0), down: None, vth: 0.4 }), (5, Gate { up: None, down: Some(1), vth: 0.4 })].into();
        let l = Level { vth: 0.4, hyst: 5e-3, hi: 3.3, lo: 0.05, tpd: Some(10e-6), od: true };
        let m: BTreeMap<usize, Level> = [(4, l), (5, l)].into();
        let eq = record(&a, &g, &m, 8e-6, &[(4, (20e-6, 0.0)), (5, (20e-6, 0.0))].into());
        let got = gates(&mut Dut::Record(&eq), &a).unwrap();
        assert_eq!((got[&4].up, got[&4].down, got[&5].up, got[&5].down), (Some(0), None, None, Some(1)), "{got:?}");
        for o in [4, 5] {
            let x = level(&mut Dut::Record(&eq), &a, o, &got[&o]).unwrap().unwrap();
            assert!((x.vth - 0.4).abs() < 5e-3 && x.od && (x.lo - 0.05).abs() < 0.02 && (x.tpd.unwrap() / 10e-6 - 1.0).abs() < 0.25, "{o}: {x:?}");
        }
    }

    #[test]
    fn complementary_outputs_switch_opposite_ways() {
        let a = Part { roles: roles_of(&names("IN+ IN- VCC VEE OUT+ OUT-")).unwrap(), vp: 3.3 };
        let g: BTreeMap<usize, Gate> = [(4, Gate { up: Some(0), down: Some(1), vth: 1.65 }), (5, Gate { up: Some(1), down: Some(0), vth: 1.65 })].into();
        let l = Level { vth: 1.65, hyst: 0.0, hi: 1.4, lo: 1.0, tpd: Some(800e-12), od: false };
        let eq = record(&a, &g, &[(4, l), (5, l)].into(), 12e-3, &[(4, (1.6e-9, 0.0)), (5, (1.6e-9, 0.0))].into());
        let got = gates(&mut Dut::Record(&eq), &a).unwrap();
        assert_eq!((got[&4].up, got[&4].down, got[&5].up, got[&5].down), (Some(0), Some(1), Some(1), Some(0)), "{got:?}");
        let x = level(&mut Dut::Record(&eq), &a, 4, &got[&4]).unwrap().unwrap();
        assert!((x.hi - 1.4).abs() < 0.03 && (x.lo - 1.0).abs() < 0.03, "{x:?}");
    }
}
