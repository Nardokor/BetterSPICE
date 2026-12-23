//! The held bench: every pin swept against one reference pin, the other pins held at a set of voltages, the current of every pin compared.
//!
//! The pair sweep leaves the other pins open. Some vendor models have no operating point there: Koren's tubes divide by the screen voltage, which an open
//! screen grid leaves at 0; a macromodel's gain stage referred to an open pin has nothing to refer to. Only when the vendor model alone does not solve in
//! ngspice with its pins open does this bench stand in, with the same limits, on the levels at which the vendor model alone does solve.

use super::*;

/// The voltages the other pins are held at.
const LEVELS: [f64; 4] = [0.0, 5.0, -5.0, 50.0];

#[derive(Clone, Debug)]
pub(super) struct Held {
    /// the reference pin
    pub ground: usize,
    /// the levels that solve
    pub levels: Vec<f64>,
    /// a pin pair without an operating point of the vendor model alone, the other pins open
    pub open: (usize, usize),
}

impl Held {
    pub fn text(&self, names: &[String]) -> String {
        let l: Vec<String> = self.levels.iter().map(|v| spnum(*v)).collect();
        let pin = |k: usize| names.get(k).cloned().unwrap_or_else(|| (k + 1).to_string());
        format!(
            "every pin against {}, the other pins held at {} V, all pin currents compared: with the other pins open the vendor model alone has no operating point in ngspice (pins {} and {})",
            pin(self.ground),
            l.join(", "),
            pin(self.open.0),
            pin(self.open.1)
        )
    }
}

/// The first pin pair whose sweep the vendor model alone does not solve with the other pins open.
pub(super) fn open_unsolved(rig: &mut PinRig, net: &Network, vmax: f64, r: f64) -> Result<Option<(usize, usize)>, NgFail> {
    let mut found = None;
    for (a, b) in bench_pairs(net, pairs(net, MAX_PAIRS).0) {
        rig.nodes = (0..net.npins).map(|k| if k == b { "0".to_string() } else { format!("p{k}") }).collect();
        let mut src: Vec<String> = (0..net.npins).filter(|&k| k != b).map(|k| format!("rlp{k} p{k} 0 1e9")).collect();
        src.extend(["v1 s 0 dc 0".to_string(), "vmp s sp 0".into(), format!("rbp sp p{a} {r}")]);
        match rig.run("vendor dc", &src, &format!(".dc v1 {} {} {}", spnum(-vmax), spnum(vmax), spnum(vmax / 200.0))) {
            Ok(_) => {}
            Err(e) if e.fatal || rig.dead => return Err(e),
            Err(_) => {
                found = Some((a, b));
                break;
            }
        }
    }
    rig.nodes = vec!["0".into(); net.npins];
    Ok(found)
}

/// One run with every pin but `g` swept in a copy of its own; `both` puts the network beside each vendor copy.
fn run(rig: &mut PinRig, net: &Network, g: usize, level: f64, r: f64, both: bool, bias: f64, ana: &str) -> Result<Plot, NgFail> {
    let swept: Vec<usize> = (0..net.npins).filter(|&k| k != g).collect();
    let mut src = if both { spice_subckt(net, "md1_equiv_net") } else { vec![] };
    src.push(format!("v1 s 0 dc {} ac 1", spnum(bias)));
    src.push(format!("vh h 0 dc {}", spnum(level)));
    for (i, &a) in swept.iter().enumerate() {
        for c in if both { &["p", "q"][..] } else { &["p"][..] } {
            let node = |k: usize| if k == g { "0".to_string() } else { format!("{c}{a}n{k}") };
            for &k in &swept {
                src.push(format!("vm{c}{a}n{k} {} {c}{a}m{k} 0", if k == a { "s" } else { "h" }));
                src.push(format!("rm{c}{a}n{k} {c}{a}m{k} {} {}", node(k), spnum(r)));
            }
            let nodes: Vec<String> = (0..net.npins).map(node).collect();
            match (*c, i) {
                ("p", 0) => rig.nodes = nodes,
                ("p", _) => src.push(format!("x{c}{a} {} {}", nodes.join(" "), rig.model)),
                _ => src.push(format!("x{c}{a} {} md1_equiv_net", nodes.join(" "))),
            }
        }
    }
    let o = rig.run(if both { "network held" } else { "vendor held" }, &src, ana);
    rig.nodes = vec!["0".into(); net.npins];
    o
}

/// The held bench of a network whose pair sweep did not run. None when the vendor model solves with its pins open (then the
/// network is at fault), or has no reference pin and two levels it solves at. A model with heat pins keeps the pair sweep, which holds them at 25 degrees.
pub(super) fn check(rig: &mut PinRig, net: &Network, names: &[String], vmax: f64, r: f64) -> Result<Option<(Checked, Held)>, NgFail> {
    if !(3..=10).contains(&net.npins) || net.units.len() > 200 || time_span(net).is_some() || !net.heat.is_empty() {
        return Ok(None);
    }
    let Some(open) = open_unsolved(rig, net, vmax, r)? else { return Ok(None) };
    // reference candidates: a pin named ground, source, cathode or emitter first, never one that a voltage source drives
    let drive = driven_pins(net);
    let named = |k: usize| {
        let n = names.get(k).map(|n| n.to_ascii_uppercase()).unwrap_or_default();
        super::super::role(&n) == super::super::Role::Ground || matches!(n.as_str(), "S" | "SOURCE" | "K" | "C" | "CATHODE" | "E" | "EMITTER")
    };
    let mut order: Vec<usize> = (0..net.npins).filter(|k| !drive.contains(k)).collect();
    order.sort_by_key(|&k| !named(k));
    let dc = format!(".dc v1 {} {} {}", spnum(-vmax), spnum(vmax), spnum(vmax / 200.0));
    for g in order {
        let mut levels = vec![];
        for l in LEVELS {
            match run(rig, net, g, l, r, false, 0.0, &dc) {
                Ok(_) => levels.push(l),
                Err(e) if e.fatal || rig.dead => return Err(e),
                Err(_) => {}
            }
        }
        if levels.len() < 2 {
            continue;
        }
        let mut out = Checked { pairs: net.npins - 1, all_pairs: net.npins - 1, vmax, bench_r: r, ..Default::default() };
        for &l in &levels {
            let p = run(rig, net, g, l, r, true, 0.0, &dc)?;
            compare(&p, net, g, l, &mut out, false)?;
            // the slopes beside 0 V, where a law may have a corner
            for bias in [0.2 * vmax, -0.2 * vmax] {
                let p = run(rig, net, g, l, r, true, bias, ".ac dec 2 1k 100meg")?;
                compare(&p, net, g, l, &mut out, true)?;
            }
        }
        return Ok(Some((out, Held { ground: g, levels, open })));
    }
    Ok(None)
}

/// The worst deviation of every pin current of one run into `out`, with the error measures of the pair sweep.
fn compare(p: &Plot, net: &Network, g: usize, level: f64, out: &mut Checked, ac: bool) -> Result<(), NgFail> {
    let swept: Vec<usize> = (0..net.npins).filter(|&k| k != g).collect();
    let missing = || nofail("no pin currents in the held bench");
    let mag = |c: &(f64, f64)| c.0.hypot(c.1);
    for &a in &swept {
        for &k in &swept {
            let (np, nq) = (format!("i(vmp{a}n{k})"), format!("i(vmq{a}n{k})"));
            if ac {
                let (Some(x), Some(y)) = (p.cget(&np), p.cget(&nq)) else { return Err(missing()) };
                let m = x.iter().map(mag).fold(0.0_f64, f64::max);
                for (x, y) in x.iter().zip(y) {
                    out.ac = out.ac.max(mag(&(y.0 - x.0, y.1 - x.1)) / (mag(x) + 1e-3 * m + 1e-15));
                }
            } else {
                let (Some(x), Some(y)) = (p.get(&np), p.get(&nq)) else { return Err(missing()) };
                let m = x.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
                for (i, (x, y)) in x.iter().zip(y).enumerate() {
                    let e = (y - x).abs() / (x.abs() + 1e-9 + 1e-6 * m);
                    if e > out.dc {
                        out.dc = e;
                        out.worst = format!("pins {}-{} at {:.3} V, current of pin {} with the others at {} V", a + 1, g + 1, p.x.get(i).copied().unwrap_or(0.0), k + 1, spnum(level));
                    }
                }
            }
        }
    }
    Ok(())
}
