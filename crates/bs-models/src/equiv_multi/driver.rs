//! Half-bridge gate drivers: the vendor's own network (network.rs), proven in a half bridge instead of by sweeps between
//! its pins.
//!
//! The pin check drives the floating high side of a driver against its ground, where many vendor models do not converge
//! or run out of time. Here the driver works: 12 V supply, a bootstrap diode and capacitor, a gate of 1 nF behind 5 ohm on
//! each output, and a switch node that rises to 48 V while the high side is on. The vendor model runs in ngspice, the
//! network in the live engine. Every edge of both gates and their levels are compared over two switching periods.

use super::linear::at;
use super::network::{pct, Network};
use super::switcher::{live_tran, network_of, proven, vendor_first, vendor_tran, Bench, Traces};
use super::proof::Circuit;
use super::*;
use std::time::Instant;

/// Largest difference of a gate level, relative to the supply.
pub const LEVEL_LIMIT: f64 = 0.02;
/// Largest difference of an edge, relative to its delay from the input edge.
pub const DELAY_LIMIT: f64 = 0.05;
/// Differences below this are the time step of the two runs (s).
const TIME_FLOOR: f64 = 2e-9;
/// Gate supply, then the level of the inputs: 5 V, or the supply for a part with CMOS inputs (UCC27200). LM5113 drives 5 V
/// gates.
const SUPPLIES: [f64; 2] = [12.0, 5.0];
const BUS: f64 = 48.0;
/// First period, period, end of the run (s).
const START: f64 = 20e-6;
const PERIOD: f64 = 20e-6;
const STOP: f64 = START + 2.0 * PERIOD;
/// Largest time steps (s). The fine one follows when the coarse run is over a limit: a step of 20 ns moves a sharp edge by
/// several nanoseconds in either simulator.
const TMAX: [f64; 2] = [20e-9, 4e-9];
/// High-side input, low-side input and switch node: on and off, from the start of a period (s).
const HI: (f64, f64) = (1e-6, 8e-6);
const LI: (f64, f64) = (11e-6, 18e-6);
const HS: (f64, f64) = (2e-6, 10e-6);
const SIGNALS: [&str; 3] = ["V(HO)", "V(HS)", "V(LO)"];

/// The net of each pin in the half bridge, when the pins are those of a half-bridge driver.
pub fn nets_of(pins: &[String]) -> Option<Vec<String>> {
    // NCP5181 names the bridge HB and the boot supply VB
    let bridge = pins.iter().any(|p| p.eq_ignore_ascii_case("VB")) && !pins.iter().any(|p| ["HS", "VS", "SH"].contains(&p.to_ascii_uppercase().as_str()));
    let nets: Option<Vec<String>> = pins
        .iter()
        .map(|p| {
            Some(
                match p.to_ascii_uppercase().as_str() {
                    "VDD" | "VCC" | "GVDD" | "EN" => "VDD",
                    "COM" | "VSS" | "GND" => "0",
                    "HI" | "HIN" | "INH" => "HI",
                    "LI" | "LIN" | "INL" | "INL-" => "LI",
                    "HB" if bridge => "HS",
                    "HB" | "VB" | "BST" => "HB",
                    "HS" | "VS" | "SH" => "HS",
                    "HO" | "GH" | "HOH" | "HOL" | "DRVH" => "HO",
                    "LO" | "GL" | "LOH" | "LOL" | "DRVL" => "LO",
                    "DT" => "DT",
                    "NC" => "NC",
                    _ => return None,
                }
                .to_string(),
            )
        })
        .collect();
    nets.filter(|n| ["VDD", "0", "HI", "LI", "HB", "HS", "HO", "LO"].iter().all(|x| n.iter().any(|y| y == x)))
}

/// Points of a wave that is `v` in the window `w` of both periods and 0 V outside it, the other way round when `low`.
fn pulses(w: (f64, f64), v: f64, edge: f64, low: bool) -> Vec<(f64, f64)> {
    let (off, on) = if low { (v, 0.0) } else { (0.0, v) };
    let mut p = vec![(0.0, 0.0), (1e-6, off)];
    for k in 0..2 {
        let t = START + k as f64 * PERIOD;
        p.extend([(t + w.0, off), (t + w.0 + edge, on), (t + w.1, on), (t + w.1 + edge, off)]);
    }
    p
}

/// How the part is driven.
#[derive(Clone, Copy, Debug)]
struct Drive {
    /// gate supply and input level (V)
    vdd: f64,
    level: f64,
    /// the low-side input is active low
    low: bool,
}

/// The ways a part is tried, in order.
fn drives() -> Vec<Drive> {
    SUPPLIES.iter().flat_map(|&vdd| [5.0, vdd].into_iter().take(if vdd > 5.0 { 2 } else { 1 }).flat_map(move |level| [false, true].map(|low| Drive { vdd, level, low }))).collect()
}

/// The half bridge.
fn bench(nets: &[String], d: &Drive) -> Bench {
    let Drive { vdd, level, low } = *d;
    let mut b = Bench::new();
    b.pwl("DD", "VDD", &[(0.0, 0.0), (5e-6, vdd)]);
    b.pwl("HI", "HI", &pulses(HI, level, 10e-9, false));
    b.pwl("LI", "LI", &pulses(LI, level, 10e-9, low));
    b.pwl("HS", "HS", &pulses(HS, BUS, 50e-9, false));
    b.d("B", "VDD", "HB");
    b.c("B", "HB", "HS", 100e-9, vdd - 1.0);
    b.r("GH", "HO", "GH", 5.0);
    b.c("GH", "GH", "HS", 1e-9, 0.0);
    b.r("GL", "LO", "GL", 5.0);
    b.c("GL", "GL", "0", 1e-9, 0.0);
    if nets.iter().any(|n| n == "DT") {
        b.r("DT", "DT", "0", 10e3);
    }
    b
}

/// What both gates do from the first period on.
#[derive(Debug, Clone)]
struct Gates {
    /// time (s) and direction of every crossing of half the supply, of the high side and of the low side
    edges: [Vec<(f64, bool)>; 2],
    /// highest and lowest level at the middle of every half period (V)
    levels: Vec<f64>,
}

fn gates(w: &Traces, vdd: f64) -> Gates {
    let (t, y) = (&w.0, &w.1);
    let high: Vec<f64> = y[0].iter().zip(&y[1]).map(|(a, b)| a - b).collect();
    let sides = [&high, &y[2]];
    let edges = sides.map(|v| {
        let (mut e, mid) = (vec![], vdd / 2.0);
        for k in 1..t.len() {
            if t[k] >= START && (v[k - 1] > mid) != (v[k] > mid) {
                e.push((t[k - 1] + (t[k] - t[k - 1]) * (mid - v[k - 1]) / (v[k] - v[k - 1]), v[k] > mid));
            }
        }
        e
    });
    let mut levels = vec![];
    for v in sides {
        for k in 0..2 {
            for w in [HI, LI] {
                levels.push(at(t, v, START + k as f64 * PERIOD + w.1 - 0.5e-6));
            }
        }
    }
    Gates { edges, levels }
}

impl Gates {
    /// Both gates go high and low once in every period, up to most of the supply.
    fn switch(&self, vdd: f64) -> bool {
        self.levels.iter().fold(0.0f64, |m, v| m.max(*v)) > 0.7 * vdd && self.levels.chunks(4).all(|l| l.iter().any(|v| *v > 0.7 * vdd)) && self.edges.iter().all(|e| e.len() == 4 || (e.len() == 3 && !e[0].1))
    }
}

/// The input edge before `t`.
fn input_edge(t: f64) -> f64 {
    let x = (t - START).rem_euclid(PERIOD);
    t - x + [LI.1, LI.0, HI.1, HI.0].into_iter().find(|e| x >= *e).unwrap_or(LI.1 - PERIOD)
}

/// Largest difference of the levels (relative to the supply), of the delays (relative, over the time step) and of the
/// delays in seconds. Infinite when the gates do not switch the same way.
fn differences(vendor: &Gates, live: &Gates, vdd: f64) -> (f64, f64, f64) {
    let dl = vendor.levels.iter().zip(&live.levels).map(|(a, b)| (a - b).abs() / vdd).fold(0.0, |m, x| if x.is_nan() { f64::INFINITY } else { f64::max(m, x) });
    let (mut rel, mut abs) = (0.0f64, 0.0f64);
    for (a, b) in vendor.edges.iter().zip(&live.edges) {
        if a.len() != b.len() || a.iter().zip(b).any(|(x, y)| x.1 != y.1) {
            return (dl, f64::INFINITY, f64::INFINITY);
        }
        for (x, y) in a.iter().zip(b) {
            let d = (x.0 - y.0).abs();
            abs = abs.max(d);
            if d > TIME_FLOOR {
                rel = rel.max(d / (x.0 - input_edge(x.0)).max(1e-12));
            }
        }
    }
    (dl, rel, abs)
}

/// The vendor's network in a half bridge, against the vendor model in the same circuit. `Ok(None)` with a reason: its
/// gates do not switch, or they differ by more than the limits.
pub fn try_driver(job: &EquivJob, raw: (&Deck, &str), conv: Option<(&Deck, &str)>, pins: &[String], timeout: Duration, dead: &mut bool, why: &mut Option<String>) -> Result<Option<EquivOut>, NgFail> {
    let Some(nets) = nets_of(pins) else { return Ok(None) };
    let dbg = std::env::var_os("BSPICE_EQUIV_DEBUG").is_some();
    let mut no = |m: String| {
        if dbg {
            eprintln!("driver[{}]: {m}", job.mpn);
        }
        *why = Some(if m.starts_with("over ") { format!("driver circuit: {m}") } else { format!("{}: {m}", Circuit::Driver.not_compared()) });
        Ok(None)
    };
    let (net, ..): (Network, _, _, _) = match network_of(raw, conv, &job.kind, pins.len()) {
        Ok(x) => x,
        Err(m) => return no(m.into()),
    };
    let t0 = Instant::now();
    let (mut found, mut last) = (None, String::new());
    for d in drives() {
        let left = (timeout * 4).saturating_sub(t0.elapsed());
        if left.is_zero() {
            break;
        }
        match live_tran(bench(&nets, &d), &nets, &net, STOP, TMAX[0], left, &SIGNALS) {
            Ok(w) => {
                let g = gates(&w, d.vdd);
                if g.switch(d.vdd) {
                    found = Some((d, g));
                    break;
                }
                last = format!("{} edges of the high side and {} of the low side in two periods", g.edges[0].len(), g.edges[1].len());
            }
            Err(m) => last = m.into(),
        }
    }
    let Some((drive, mut live)) = found else { return no(format!("its gates do not switch in the live engine: {last}")) };
    let b = bench(&nets, &drive);
    let (mut err, mut worst, mut figures) = (f64::INFINITY, f64::INFINITY, String::new());
    for h in TMAX {
        if h != TMAX[0] {
            live = match live_tran(bench(&nets, &drive), &nets, &net, STOP, h, timeout * 4, &SIGNALS) {
                Ok(w) => gates(&w, drive.vdd),
                Err(m) => return no(format!("over the limit: {figures}. With a fine time step: {m}")),
            };
        }
        let vendor = match vendor_first(raw, conv, dead, |d, m, mode| vendor_tran(&b, &nets, d, mode, m, STOP, h, timeout * 4, &SIGNALS))? {
            Ok(w) => gates(&w, drive.vdd),
            Err(m) => return no(m.into()),
        };
        let (dl, rel, abs) = differences(&vendor, &live, drive.vdd);
        if dbg {
            eprintln!("driver[{}]: step {h} vendor {vendor:?} live {live:?}", job.mpn);
        }
        if !(abs.is_finite() && dl.is_finite()) {
            return no("over the limit: the gates switch at other times than the vendor model's".into());
        }
        figures = format!("gate levels {}, edges {} ns or {} of their delay", pct(dl), sig(abs * 1e9), pct(rel));
        err = (dl / LEVEL_LIMIT).max(rel / DELAY_LIMIT);
        worst = dl.max(rel);
        if err <= 1.0 {
            break;
        }
    }
    if !(err <= 1.0) {
        return no(format!("over the limit: {figures}"));
    }
    let n = net.units.len();
    let detail = format!(
        "The vendor's own network, {n} elements and {} internal nodes, in a half bridge with a {} V supply, {} V inputs, a 48 V switch node and 1 nF on each gate, over two periods of 20 us from 20 us on. Low-side input active {}. Largest difference from the vendor model: {figures}. Limits: levels {} of the supply, edges {} of their delay or {} ns.",
        net.nodes,
        sig(drive.vdd),
        sig(drive.level),
        if drive.low { "low" } else { "high" },
        pct(LEVEL_LIMIT),
        pct(DELAY_LIMIT),
        sig(TIME_FLOOR * 1e9)
    );
    match proven(job, &net, &bench(&nets, &drive).held(START).doc(&nets, &net), err, worst, "half bridge", &[format!("largest difference: {figures}")], detail) {
        Ok(o) => Ok(Some(o)),
        Err(m) => no(m.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pins(s: &str) -> Vec<String> {
        s.split_whitespace().map(|x| x.to_string()).collect()
    }

    #[test]
    fn only_the_pins_of_a_half_bridge_driver_get_the_circuit() {
        assert_eq!(nets_of(&pins("VCC HIN LIN com VB HO VS LO")).unwrap(), pins("VDD HI LI 0 HB HO HS LO"));
        assert_eq!(nets_of(&pins("LI HI EN VDD VSS HB HO HS LO")).unwrap()[2], "VDD");
        // NCP5181: HB is the bridge, VB the boot supply
        assert_eq!(nets_of(&pins("HIN LIN GND DRVL VCC HB DRVH VB")).unwrap(), pins("HI LI 0 LO VDD HS HO HB"));
        assert_eq!(nets_of(&pins("BOOT COMP EN FB GND HDRV LDRV SW VDD")), None);
        assert_eq!(nets_of(&pins("VCC HIN COM VB HO VS")), None);
    }

    #[test]
    fn a_late_edge_and_a_low_gate_count_and_a_missing_edge_is_no_match() {
        let g = |d: f64, v: f64| Gates { edges: [vec![(START + HI.0 + d, true), (START + HI.1 + d, false)], vec![(START + LI.0 + d, true)]], levels: vec![v, 0.0] };
        let (dl, rel, abs) = differences(&g(100e-9, 12.0), &g(110e-9, 11.4), 12.0);
        assert!((dl - 0.05).abs() < 1e-9 && (rel - 0.1).abs() < 1e-3 && (abs - 10e-9).abs() < 1e-13, "{dl} {rel} {abs}");
        let mut m = g(100e-9, 12.0);
        m.edges[1].clear();
        assert!(differences(&g(100e-9, 12.0), &m, 12.0).1.is_infinite());
    }

    /// Two inputs with an RC delay each, a floating high side, in PSpice's text.
    const HB: &str = "* t\n.SUBCKT MYHB HI LI VDD VSS HB HS HO LO\nRH HI H1 1k\nCH H1 VSS 100p\nRL LI L1 1k\nCL L1 VSS 100p\nEH H2 HS VALUE={IF(V(H1,VSS)>2.5,V(HB,HS),0)}\nRHO H2 HO 3\nEL L2 VSS VALUE={IF(V(L1,VSS)>2.5,V(VDD,VSS),0)}\nRLO L2 LO 3\nRQ VDD VSS 10k\nRB HB HS 100k\n.ENDS\n";

    #[test]
    fn a_half_bridge_driver_runs_live_against_its_vendor_model() {
        bs_ngspice::require_ngspice!();
        let dir = std::env::temp_dir().join(format!("bs-driver-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("d.lib");
        std::fs::write(&file, HB).unwrap();
        let job = EquivJob { id: "d".into(), mpn: "MYHB".into(), kind: "other".into(), path: file, line: 2, native_only: false, mode: "multi".into() };
        let mut w = crate::equiv::EquivWorker::new(vec![]);
        w.timeout = Duration::from_secs(20);
        w.circuit_first = true;
        let r = w.run_multi(&job, &[]);
        let o = r.chosen.unwrap_or_else(|| panic!("not live: {:?} {:?}", r.why, r.rejected.map(|x| x.reason)));
        assert_eq!(o.family, "network");
        assert!(o.err <= 1.0 && o.detail.contains("half bridge"), "{} {}", o.err, o.detail);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_driver_without_its_half_bridge_run_is_not_live() {
        bs_ngspice::require_ngspice!();
        let dir = std::env::temp_dir().join(format!("bs-driver-left-out-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("d.lib");
        std::fs::write(&file, HB).unwrap();
        let mut w = crate::equiv::EquivWorker::new(vec![]);
        w.timeout = Duration::from_secs(20);
        w.no_circuit = true;
        let mut run = |mode: &str| w.run_multi(&EquivJob { id: "d".into(), mpn: "MYHB".into(), kind: "other".into(), path: file.clone(), line: 2, native_only: false, mode: mode.into() }, &[]);
        for mode in ["multi", "network", "nport"] {
            let r = run(mode);
            assert!(r.chosen.is_none(), "{mode}: live by its pins: {:?}", r.chosen.map(|o| o.how));
            assert!(r.why.as_deref().is_some_and(|w| w.starts_with("not compared in a half bridge")), "{mode}: {:?}", r.why);
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}
