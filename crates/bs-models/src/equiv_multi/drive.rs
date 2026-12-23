//! The driven bench of parts with a control pin (transistor, triode, thyristor, optocoupler, latch, gate):
//! `data/drive-pins.tsv`, one row per catalogue id and section. The main pin gets its voltage through a load, the common
//! pin is at 0 V, and the control pins run between their off and on levels, on the vendor model and the network side by
//! side. A pin sweep with every other pin open never turns such a part on.
//!
//! Columns: id, part, type, section, main, common, main volts, load, control, low, high, control resistance, tie, clocked,
//! source. Pins are positions in the `.subckt` line, from 1. Main `-`: every pin the row does not name is an output.
//! Type `fault`: the vendor model misses a connection, so it never works; the source says which.
//! Common `-`: the model uses node 0. Tie: `2=0` holds pin 2 at 0 V. Clocked: `yes 1` pulses pin 1.

use crate::fit_error::FitError;
use super::network::{pct, spice_subckt, spnum, Network};
use super::{nofail, PinRig};
use crate::ng::NgFail;
use std::collections::HashMap;
use std::sync::OnceLock;

const TABLE: &str = include_str!("../../data/drive-pins.tsv");
/// Ohm on an output of a part without a main pin, to the middle of the control levels: an open collector pulls it down.
const OUTPUT_R: f64 = 1e4;
/// Ohm on a pin that stays open (the base of a phototransistor), to ground.
const OPEN_R: f64 = 1e7;
/// Volt: what the solver's current tolerance makes on an open pin is 1e-5.
const OPEN_FLOOR: f64 = 1e-3;
/// Clock pulses with the inputs at each level: enough to fill an 8 bit shift register.
const PULSES: usize = 12;
/// The vendor model answers when its main pin (or an output) moves by this part of its range.
const MOVES: f64 = 0.1;
/// Levels of the control sweep.
const STEPS: usize = 10;

/// One section of a part and how to drive it; pins count from 0.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    /// stays on after its gate drive ends
    pub latch: bool,
    /// also runs with main and gate at the opposite polarity
    pub both: bool,
    pub section: usize,
    pub main: Option<usize>,
    pub common: Option<usize>,
    pub volts: f64,
    pub load: f64,
    pub control: Vec<usize>,
    pub low: f64,
    pub high: f64,
    pub control_r: f64,
    pub tie: Vec<(usize, f64)>,
    pub clock: Vec<usize>,
    /// what the vendor model leaves unconnected
    pub fault: Option<String>,
}

/// What the driven bench measured: worst relative deviations over all runs of all sections.
#[derive(Clone, Debug, Default)]
pub struct Driven {
    /// worst pin voltage deviation (fraction)
    pub v: f64,
    /// worst control or tie current deviation (fraction)
    pub i: f64,
    pub worst: String,
    pub sections: usize,
    /// what moved in the vendor model, first section
    pub moved: String,
    /// why the bench proves nothing: a section that did not answer
    pub idle: Option<String>,
}

impl Driven {
    pub fn worst_raw(&self) -> f64 {
        self.v.max(self.i)
    }
}

fn parse(line: &str) -> Result<(&str, Row), FitError> {
    let c: Vec<&str> = line.split('\t').map(str::trim).collect();
    if c.len() != 15 || c[14].is_empty() {
        return Err(format!("{} columns, or no source", c.len()).into());
    }
    if c[2] == "fault" {
        return Ok((c[0], Row { fault: Some(c[14].into()), ..Default::default() }));
    }
    let pin = |s: &str| s.parse::<usize>().ok().and_then(|p| p.checked_sub(1)).ok_or_else(|| format!("no pin position: {s}"));
    let some = |s: &str| if s == "-" { Ok(None) } else { pin(s).map(Some) };
    let num = |s: &str| s.parse::<f64>().ok().filter(|v| v.is_finite()).ok_or_else(|| format!("no number: {s}"));
    let clock = match c[13].strip_prefix("yes") {
        Some(p) => p.split(',').map(|p| pin(p.trim())).collect::<Result<Vec<_>, _>>()?,
        None if c[13] == "no" => vec![],
        None => return Err(format!("clocked {}", c[13]).into()),
    };
    let mut control = c[8].split(',').map(|p| pin(p.trim())).collect::<Result<Vec<_>, _>>()?;
    // a clock pin is pulsed, also when the row lists it as an input
    control.retain(|k| !clock.contains(k));
    let tie = match c[12] {
        "-" => vec![],
        t => t
            .split(',')
            .map(|x| x.split_once('=').ok_or_else(|| FitError::from(format!("tie {x}"))).and_then(|(p, v)| Ok((pin(p.trim())?, num(v.trim())?))))
            .collect::<Result<Vec<_>, FitError>>()?,
    };
    let kind = c[2].to_ascii_lowercase();
    let gate = kind.contains("thyristor") && !kind.contains("mos-controlled") || kind.starts_with("triac");
    let r = Row {
        latch: gate || kind.contains("triac output"),
        both: kind.contains("triac"),
        section: c[3].parse().map_err(|_| format!("section {}", c[3]))?,
        main: some(c[4])?,
        common: some(c[5])?,
        volts: num(c[6])?,
        load: num(c[7])?,
        control,
        low: num(c[9])?,
        high: num(c[10])?,
        control_r: num(c[11])?,
        tie,
        clock,
        fault: None,
    };
    if r.control.is_empty() && r.clock.is_empty() || r.low == r.high || r.control_r <= 0.0 || (r.main.is_some() && r.load <= 0.0) {
        return Err("nothing to drive".into());
    }
    let mut all: Vec<usize> = r.main.iter().chain(&r.common).chain(&r.control).chain(&r.clock).copied().chain(r.tie.iter().map(|t| t.0)).collect();
    let n = all.len();
    all.sort_unstable();
    all.dedup();
    if all.len() != n {
        return Err("a pin used twice".into());
    }
    Ok((c[0], r))
}

/// The table's rows of a catalogue id, one per section.
pub fn rows(id: &str) -> &'static [Row] {
    static T: OnceLock<HashMap<&'static str, Vec<Row>>> = OnceLock::new();
    let t = T.get_or_init(|| {
        let mut m: HashMap<&'static str, Vec<Row>> = HashMap::new();
        for (id, r) in TABLE.lines().skip(1).filter(|l| !l.trim().is_empty()).filter_map(|l| parse(l).ok()) {
            m.entry(id).or_default().push(r);
        }
        m
    });
    t.get(id).map_or(&[], |v| v.as_slice())
}

/// One run: how the controls move, and the analysis.
struct Run {
    /// per control: the nodes of its level, off at 0 V and on at 1 V
    from: Vec<&'static str>,
    /// main and gate at the opposite polarity
    flip: bool,
    /// the sources `swp` (0 to 1), `mon` (0 to 1, the main supply) and `clk` (0 to 1)
    drive: Vec<String>,
    analysis: String,
    /// times to compare, for a transient
    at: Vec<f64>,
}

/// `(0 0 t1 v1 ...)` of the listed changes, each 1 us long.
fn steps(changes: &[(f64, f64)]) -> String {
    let mut s = String::from("PWL(0 0");
    let mut last = 0.0;
    for (t, v) in changes {
        s += &format!(" {} {} {} {}", spnum(*t), spnum(last), spnum(*t + 1e-6), spnum(*v));
        last = *v;
    }
    s + ")"
}

/// A control that follows the sweep, runs against it, stays off, stays on.
const WITH: &str = "swp 0";
const AGAINST: &str = "one swp";
const OFF: &str = "0 0";
const ON: &str = "one 0";

/// The runs of a row. `single`: one control at a time, the others off and then on, for a part that did not answer to all
/// of them together.
fn runs(r: &Row, single: bool) -> Vec<Run> {
    let n = r.control.len();
    let mut out = vec![];
    if r.latch {
        // the main supply rises first, then the gate climbs in steps and goes back to its off level
        let t = |k: usize| 1e-4 * (k + 1) as f64;
        let mut gate: Vec<(f64, f64)> = (1..=STEPS).map(|k| (t(k), k as f64 / STEPS as f64)).collect();
        gate.push((t(STEPS + 1), 0.0));
        let end = t(STEPS + 4);
        for flip in if r.both { vec![false, true] } else { vec![false] } {
            out.push(Run {
                from: vec![WITH; n],
                flip,
                drive: vec![format!("vswp swp 0 DC 0 {}", steps(&gate)), "vmon mon 0 DC 0 PWL(0 0 50u 1)".into(), "vclk clk 0 DC 0".into()],
                analysis: format!(".tran 2u {}", spnum(end)),
                at: (0..=STEPS).map(|k| t(k + 1) - 5e-6).chain([end - 5e-6]).collect(),
            });
        }
        return out;
    }
    let mut patterns = vec![vec![WITH; n]];
    if single {
        patterns = [OFF, ON].iter().flat_map(|rest| (0..n).map(|k| (0..n).map(|j| if j == k { WITH } else { *rest }).collect())).collect();
    } else if n > 1 {
        patterns.push((0..n).map(|k| if k % 2 == 1 { AGAINST } else { WITH }).collect());
    }
    if !r.clock.is_empty() {
        if n > 1 && !single {
            patterns.push((0..n).map(|k| if k % 2 == 0 { AGAINST } else { WITH }).collect());
        }
        // pulses of 4 us with the inputs at one level, then at the other; every level is compared before the next change
        let half = 4e-6;
        let start = |k: usize| half * (2 * k + 2 + if k >= PULSES { 2 } else { 0 }) as f64;
        let clock: Vec<(f64, f64)> = (0..2 * PULSES).flat_map(|k| [(start(k), 1.0), (start(k) + half, 0.0)]).collect();
        let change = start(PULSES) - 1.5 * half;
        let end = start(2 * PULSES) + half;
        for from in patterns {
            out.push(Run {
                from,
                flip: false,
                drive: vec![format!("vswp swp 0 DC 0 {}", steps(&[(change, 1.0)])), "vmon mon 0 DC 1".into(), format!("vclk clk 0 DC 0 {}", steps(&clock))],
                analysis: format!(".tran 100n {}", spnum(end)),
                at: clock.iter().map(|c| c.0).chain([change, end]).map(|t| t - 2e-7).collect(),
            });
        }
        return out;
    }
    for from in patterns {
        out.push(Run {
            from,
            flip: false,
            drive: vec!["vswp swp 0 DC 0".into(), "vmon mon 0 DC 1".into(), "vclk clk 0 DC 0".into()],
            analysis: format!(".dc vswp 0 1 {}", spnum(1.0 / STEPS as f64)),
            at: vec![],
        });
    }
    out
}

/// The value of a transient vector at time `t`.
fn at(x: &[f64], y: &[f64], t: f64) -> f64 {
    let k = x.partition_point(|a| *a < t).clamp(1, x.len() - 1);
    let (a, b) = (x[k - 1], x[k]);
    if b > a { y[k - 1] + (y[k] - y[k - 1]) * ((t - a) / (b - a)).clamp(0.0, 1.0) } else { y[k] }
}

/// Runs every section. Err when ngspice produced no result.
pub fn check(rig: &mut PinRig, net: &Network, names: &[String], rows: &[Row]) -> Result<Driven, NgFail> {
    let mut out = Driven { sections: rows.len(), ..Default::default() };
    let name = |k: usize| names.get(k).cloned().unwrap_or_else(|| format!("pin {}", k + 1));
    out.idle = rows.iter().find_map(|r| r.fault.clone());
    for r in rows.iter().filter(|r| r.fault.is_none()) {
        let mut moved: Option<String> = None;
        let mut stays = true;
        for single in [false, true] {
            if single && (moved.is_some() || r.latch || r.control.len() < 2) {
                break;
            }
            for run in runs(r, single) {
                let (m, s) = one(rig, net, &name, r, &run, &mut out)?;
                moved = moved.or(m);
                // the opposite polarity is only compared: a plain thyristor blocks there
                stays &= s || run.flip;
            }
        }
        let place = if rows.len() > 1 { format!(" in section {}", r.section) } else { String::new() };
        match moved {
            None => out.idle = out.idle.take().or(Some(format!("driven at its control pins, nothing moved{place}"))),
            Some(_) if r.latch && !stays => out.idle = out.idle.take().or(Some(format!("the vendor model did not stay on without its gate drive{place}"))),
            Some(m) if out.moved.is_empty() => out.moved = m,
            _ => {}
        }
    }
    Ok(out)
}

/// One run. Gives what moved in the vendor model and whether its main pin stayed on after the gate drive.
fn one(rig: &mut PinRig, net: &Network, name: &dyn Fn(usize) -> String, r: &Row, run: &Run, out: &mut Driven) -> Result<(Option<String>, bool), NgFail> {
    let sign = if run.flip { -1.0 } else { 1.0 };
    // the input of an optocoupler keeps its polarity
    let gate_sign = if run.flip && r.tie.is_empty() { -1.0 } else { 1.0 };
    let (low, high) = (r.low * gate_sign, r.high * gate_sign);
    let mut src = run.drive.clone();
    src.push(format!("vmid mid 0 DC {}", spnum((low + high) / 2.0)));
    src.push("vone one 0 DC 1".into());
    let mut currents: Vec<(String, String)> = vec![];
    for side in ["p", "q"] {
        if let Some(k) = r.main {
            src.push(format!("em{side} m{side} 0 mon 0 {}", spnum(r.volts * sign)));
            src.push(format!("rm{side} m{side} {side}{k} {}", spnum(r.load)));
        }
        for (k, v) in &r.tie {
            src.push(format!("vt{side}{k} {side}{k} 0 DC {}", spnum(*v)));
        }
        for (k, from) in r.control.iter().zip(run.from.iter().copied()).chain(r.clock.iter().map(|k| (k, "clk 0"))) {
            src.push(format!("vb{side}{k} b{side}{k} 0 DC {}", spnum(low)));
            src.push(format!("ec{side}{k} c{side}{k} b{side}{k} {from} {}", spnum(high - low)));
            src.push(format!("vc{side}{k} c{side}{k} d{side}{k} DC 0"));
            src.push(format!("rc{side}{k} d{side}{k} {side}{k} {}", spnum(r.control_r)));
        }
        for k in (0..net.npins).filter(|k| !r.takes(*k)) {
            src.push(if r.main.is_some() { format!("rf{side}{k} {side}{k} 0 {}", spnum(OPEN_R)) } else { format!("rf{side}{k} {side}{k} mid {}", spnum(OUTPUT_R)) });
        }
    }
    currents.extend(r.control.iter().chain(&r.clock).map(|k| (format!("i(vcp{k})"), format!("i(vcq{k})"))));
    currents.extend(r.tie.iter().map(|(k, _)| (format!("i(vtp{k})"), format!("i(vtq{k})"))));
    let nodes = |side: &str| -> Vec<String> { (0..net.npins).map(|k| if r.common == Some(k) { "0".to_string() } else { format!("{side}{k}") }).collect() };
    src.extend(spice_subckt(net, "md1_equiv_net"));
    src.push(format!("xeq {} md1_equiv_net", nodes("q").join(" ")));
    rig.nodes = nodes("p");
    let p = rig.run("network driven", &src, &run.analysis)?;
    let read = |n: &str| -> Result<Vec<f64>, NgFail> {
        let y = p.get(n).filter(|y| y.len() > 1 && (run.at.is_empty() || y.len() == p.x.len())).ok_or_else(|| nofail(&format!("no {n} on the driven bench")))?;
        Ok(if run.at.is_empty() { y.clone() } else { run.at.iter().map(|t| at(&p.x, y, *t)).collect() })
    };
    let peak = |v: &[f64]| v.iter().map(|x| x.abs()).fold(0.0, f64::max);
    let range = |v: &[f64]| (v.iter().copied().fold(f64::INFINITY, f64::min), v.iter().copied().fold(f64::NEG_INFINITY, f64::max));
    // relative to the reading plus 1 % of its largest one in the run
    let worst = |x: &[f64], y: &[f64], floor: f64| -> (f64, usize) {
        let top = 0.01 * peak(x) + floor;
        x.iter().zip(y).map(|(a, b)| (a - b).abs() / (a.abs() + top)).enumerate().fold((0.0, 0), |m, (n, e)| if e > m.0 { (e, n) } else { m })
    };
    let mut moved = None;
    let mut stays = true;
    for k in (0..net.npins).filter(|k| r.common != Some(*k) && !r.tie.iter().any(|t| t.0 == *k)) {
        let (x, y) = (read(&format!("v(p{k})"))?, read(&format!("v(q{k})"))?);
        let (e, n) = worst(&x, &y, if r.main.is_some() && !r.takes(k) { OPEN_FLOOR } else { 1e-6 });
        if e > out.v {
            out.v = e;
            if e >= out.i {
                out.worst = format!("pin {} at {:.4e} V vendor / {:.4e} V network, driven", name(k), x[n], y[n]);
            }
        }
        let answers = r.main == Some(k) || (r.main.is_none() && !r.takes(k));
        let (a, b) = range(&x);
        let full = if r.main.is_some() && r.volts != 0.0 { r.volts.abs() } else { a.abs().max(b.abs()).max(1e-6) };
        if answers && !run.flip && moved.is_none() && b - a > MOVES * full {
            moved = Some(format!("{} moves between {a:.4} V and {b:.4} V", name(k)));
        }
        if r.latch && r.main == Some(k) {
            // off before the gate drive, on at its high level, and still on after it
            let (off, on, end) = (x[0], x[STEPS], x[STEPS + 1]);
            stays = (end - off).abs() > 0.5 * (on - off).abs();
        }
    }
    for (a, b) in &currents {
        let (x, y) = (read(a)?, read(b)?);
        let (e, n) = worst(&x, &y, 1e-9);
        if e > out.i {
            out.i = e;
            if e > out.v {
                out.worst = format!("current of {} {:.4e} A vendor / {:.4e} A network, driven", a.trim_start_matches(|c: char| !c.is_ascii_digit()).trim_end_matches(')').parse().map_or(a.clone(), |k: usize| name(k)), x[n], y[n]);
            }
        }
    }
    Ok((moved, stays))
}

impl Row {
    /// The row names the pin.
    fn takes(&self, k: usize) -> bool {
        self.main == Some(k) || self.common == Some(k) || self.control.contains(&k) || self.clock.contains(&k) || self.tie.iter().any(|t| t.0 == k)
    }
}

/// The sentence of the record.
pub fn sentence(d: &Driven) -> String {
    let s = if d.sections > 1 { format!(" on {} sections", d.sections) } else { String::new() };
    let m = if d.moved.is_empty() { String::new() } else { format!("; {}", d.moved) };
    format!("; driven check at the control pins{s}: worst pin voltage {}, control current {}{m}", pct(d.v), pct(d.i))
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::network::translate;
    use crate::equiv_multi::network::tests::deck;

    #[test]
    fn every_row_of_the_table_reads() {
        for (n, l) in TABLE.lines().enumerate().skip(1).filter(|(_, l)| !l.trim().is_empty()) {
            if let Err(e) = parse(l) {
                panic!("line {}: {e}: {l}", n + 1);
            }
        }
        assert!(parse("x\ty\ttriode\t1\t1\t1\t200\t47000\t2\t-9\t0\t1000\t-\tno\ts").is_err(), "a pin used twice");
    }

    fn row(kind: &str, cells: &str) -> Row {
        let line = format!("id\tpart\t{kind}\t1\t{}\tsource", cells.replace(' ', "\t"));
        parse(&line).unwrap().1
    }

    fn run(text: &str, name: &str, row: Row, plant: Option<fn(&mut Network)>) -> Driven {
        let d = deck(text);
        let mut net = translate(&d, name, "other").unwrap();
        if let Some(f) = plant {
            f(&mut net);
        }
        let n = net.npins;
        let mut rig = PinRig { deck: &d, mode: crate::ng::Mode::Ltpsa, model: name.into(), nodes: vec!["0".into(); n], timeout: std::time::Duration::from_secs(30), dead: false, params: vec![], gentle: false };
        let names: Vec<String> = (1..=n).map(|k| k.to_string()).collect();
        check(&mut rig, &net, &names, &[row]).unwrap()
    }

    const LIMIT: f64 = 0.02;
    const TRANSISTOR: &str = ".subckt QR C B E\nR1 B b 4.7k\nR2 b E 47k\nQ1 C b E QX\n.model QX NPN(IS=1e-14 BF=150 VAF=80)\n.ends\n";

    /// A wrong current gain shows only when the base is driven.
    #[test]
    fn a_transistor_is_compared_in_use() {
        bs_ngspice::require_ngspice!();
        let r = || row("transistor", "1 3 5 4700 2 0 5 47000 - no");
        let ok = run(TRANSISTOR, "QR", r(), None);
        assert!(ok.worst_raw() <= LIMIT && ok.idle.is_none() && ok.moved.starts_with("1 moves between"), "{ok:?}");
        let gain: fn(&mut Network) = |n| {
            let q = n.units.iter_mut().find(|u| u.ty == "npn").unwrap();
            q.p.insert("bf".into(), serde_json::json!(50.0));
        };
        let bad = run(TRANSISTOR, "QR", r(), Some(gain));
        assert!(bad.worst_raw() > LIMIT && bad.idle.is_none(), "{bad:?}");
        // a control pin that goes nowhere proves nothing
        let off = run(TRANSISTOR, "QR", row("transistor", "1 3 5 4700 2 0 0.1 47000 - no"), None);
        assert!(off.idle.is_some(), "{off:?}");
    }

    /// An open collector output pulls its load down, and a shift register needs more than two clock pulses to answer.
    #[test]
    fn the_clock_runs_long_enough_and_outputs_have_a_load() {
        let r = Row { clock: vec![0], control: vec![1], low: 0.0, high: 5.0, control_r: 50.0, ..Default::default() };
        let run = &runs(&r, false)[0];
        assert_eq!(run.at.len(), 4 * PULSES + 2);
        assert!(run.drive[2].matches(' ').count() > 8 * 4 * 2, "{}", run.drive[2]);
        bs_ngspice::require_ngspice!();
        let oc = ".subckt OC A Y\nR1 A b 4.7k\nQ1 Y b 0 QX\n.model QX NPN(IS=1e-14 BF=150)\n.ends\n";
        let d = run_one(oc, "OC", row("logic gate or function", "- - 0 0 1 0 5 50 - no"));
        assert!(d.worst_raw() <= LIMIT && d.moved.starts_with("2 moves"), "{d:?}");
    }

    fn run_one(text: &str, name: &str, r: Row) -> Driven {
        run(text, name, r, None)
    }

    /// A thyristor of two transistors fires at its gate and stays on without it; its gate resistor alone does not latch.
    #[test]
    fn a_thyristor_must_stay_on_without_its_gate_drive() {
        bs_ngspice::require_ngspice!();
        let two = |bf: &str| format!(".subckt SCR A G K\nQ1 x G K QN\nQ2 G x A QP\nR1 G K 1k\nR2 A x 10k\n.model QN NPN(IS=1e-14 BF={bf} CJE=1n TF=1u)\n.model QP PNP(IS=1e-14 BF=2 CJE=1n TF=1u)\n.ends\n");
        let r = || row("thyristor", "1 3 24 470 2 0 5 1000 - no");
        let ok = run(&two("50"), "SCR", r(), None);
        assert!(ok.worst_raw() <= LIMIT && ok.idle.is_none(), "{ok:?}");
        let weak = run(&two("0.2"), "SCR", r(), None);
        assert!(weak.idle.is_some(), "{weak:?}");
    }
}
