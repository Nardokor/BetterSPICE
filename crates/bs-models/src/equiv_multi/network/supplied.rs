//! The supplied bench: an amplifier on its supplies, every other pin swept over the supply range, then the loop closed, the current of every
//! pin compared.
//!
//! The pair sweep leaves the supply pins open. An amplifier has no defined state there: its bias chain is off and its gain stages float, so
//! some vendor models never finish in ngspice, have no operating point, or rest in one of two states. Only then does this bench stand in, with the
//! limits of the pair sweep, on supplies at which the vendor model answers its inputs.
//!
//! Another part with supply pins (MIC4429, a gate driver) gets the same with its inputs all low and then all high, and no loop. Its supplies are
//! its row in the supply table or its pin names; every pin that is neither a supply nor named an output is an input.

use super::*;
use crate::fit_error::FitError;

/// The job mode of this bench, after a pair sweep of an amplifier that did not pass.
pub const SUPPLIED_MODE: &str = "network-supplied";
/// The same when the pair sweep never finished in ngspice.
pub const HUNG_MODE: &str = "network-supplied-hung";

/// Resistance to a signal input and in the feedback path, and to every other pin (ohms).
const IN_R: f64 = 1e3;
const PIN_R: f64 = 1e4;

/// What the pair sweep of the vendor model alone does with its supplies open.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Open {
    Hung,
    Unsolved(usize, usize),
    TwoStates(usize, usize),
}

#[derive(Clone, Debug)]
pub(super) struct Supplied {
    pub open: Open,
    pub rails: Rails,
    /// the loop was closed from the output to the inverting input
    pub looped: bool,
    /// an op-amp or comparator: a non-inverting and an inverting input around mid-supply
    pub amplifier: bool,
    /// operating points of the vendor model for the live engine
    pub points: Vec<Point>,
}

/// One operating point: `bias` is the pin whose source is at a voltage of its own, `volts` every pin of the vendor model.
#[derive(Clone, Debug)]
pub(super) struct Point {
    pub looped: bool,
    pub high: bool,
    pub bias: (usize, f64),
    pub volts: Vec<f64>,
}

/// The positive and negative supplies and the grounds the pin names say.
fn named_supplies(names: &[String]) -> (Vec<usize>, Vec<usize>, Vec<usize>) {
    let (mut pos, mut neg, mut gnd) = (vec![], vec![], vec![]);
    for (k, n) in names.iter().enumerate() {
        let u = n.trim().to_ascii_uppercase();
        match u.as_str() {
            "V-" | "VEE" | "-V" | "-VS" | "VS-" | "VNEG" | "VSN" | "VBN" | "-VCC" | "VCC-" => neg.push(k),
            "VSP" | "VBP" | "+VS" | "VS+" | "PVCC" | "PVDD" | "VCC+" | "+VCC" | "NVCC" => pos.push(k),
            "NVSS" => gnd.push(k),
            _ => match super::super::role(&u) {
                super::super::Role::Supply => pos.push(k),
                super::super::Role::Ground => gnd.push(k),
                _ => {}
            },
        }
    }
    (pos, neg, gnd)
}

/// The supplies of a part that is no amplifier with stated inputs, the ones to try in turn. Empty when it needs none or they are not known.
fn part_rails(id: &str, mpn: &str, names: &[String]) -> Vec<Rails> {
    let mut list = match supply::need(id) {
        Some(Need::Supply(r)) => vec![r.clone()],
        Some(Need::None | Need::Unknown) => vec![],
        None => {
            let (pos, neg, gnd) = named_supplies(names);
            if pos.is_empty() || (neg.is_empty() && gnd.is_empty()) {
                return vec![];
            }
            let v = supply_voltage(mpn);
            let of = |p: f64, n: f64| Rails { rails: pos.iter().map(|k| (*k, p)).chain(neg.iter().map(|k| (*k, n))).collect(), grounds: gnd.clone(), ..Default::default() };
            let logic = v != 5.0;
            if logic { vec![of(v, -v)] } else { vec![of(v, -v), of(12.0, -12.0)] }
        }
    };
    for r in &mut list {
        if r.driven.is_empty() {
            r.driven = (0..names.len()).filter(|&k| !r.takes(k) && !is_output(&names[k]) && !matches!(names[k].trim(), "?" | "NC" | "nc")).collect();
        }
    }
    list.retain(|r| !r.driven.is_empty());
    list
}

/// The part has supplies this bench can use.
pub fn has_supplies(id: &str, mpn: &str, names: &[String]) -> bool {
    !part_rails(id, mpn, names).is_empty()
}

/// The job runs this bench.
pub(super) fn is_mode(mode: &str) -> bool {
    mode == SUPPLIED_MODE || mode == HUNG_MODE
}

/// The bench on the first supplies at which the vendor model answers its inputs and has every operating point. The inner Err says why it does
/// not run.
pub(super) fn bench(job: &EquivJob, rig: &mut PinRig, net: &Network, names: &[String]) -> Result<Result<(Checked, Supplied), FitError>, NgFail> {
    let mut benches = more_amplifier_rails(job, names);
    let amplifier = !benches.is_empty();
    if !amplifier {
        benches = part_rails(&job.id, &job.mpn, names);
    }
    let mut open = if job.mode == HUNG_MODE { Some(Open::Hung) } else { None };
    let mut failed: Option<NgFail> = None;
    let mut tries = 0;
    let mut weak = None;
    for r in benches {
        match powered_check(rig, net, names, &r) {
            // anything of the part answers, and its output where it has a shut-down pin: MAX4362 stopped by it still moves a supply current
            Ok(p) if p.answers || (r.held.is_empty() && !p.idle()) => match check_on(job, rig, net, names, &r, amplifier, &mut open)? {
                Ok(done) => return Ok(done),
                // the vendor model has no operating point somewhere on these supplies: the next ones (ADCMP601 is a 5 V part)
                Err(e) => {
                    failed = Some(e);
                    tries += 1;
                    if tries == 3 {
                        break;
                    }
                }
            },
            Ok(p) if !p.idle() && weak.is_none() => weak = Some(r),
            Err(e) if e.fatal || rig.dead => return Err(e),
            _ => {}
        }
    }
    if let (0, Some(r)) = (tries, weak) {
        match check_on(job, rig, net, names, &r, amplifier, &mut open)? {
            Ok(done) => return Ok(done),
            Err(e) => failed = Some(e),
        }
    }
    Ok(Err(failed.map_or("the part does not answer its inputs on the supplies tried".to_string(), |e| e.message.chars().take(160).collect()).into()))
}

/// [`check`], or [`check_part`] of a part that is no `amplifier`, on one set of supplies. The inner Err: a bench without a solution.
/// `open`: what the vendor model does with its supplies open, read once.
#[allow(clippy::type_complexity)]
fn check_on(job: &EquivJob, rig: &mut PinRig, net: &Network, names: &[String], rails: &Rails, amplifier: bool, open: &mut Option<Open>) -> Result<Result<Result<(Checked, Supplied), FitError>, NgFail>, NgFail> {
    if open.is_none() {
        *open = open_state(rig, net, sweep_end(net, false, MAX_IC_V), ACTIVE_R)?;
    }
    let Some(open) = open.clone() else { return Ok(Ok(Err("with its supplies open the vendor model has one operating point everywhere, and the network differs there".into()))) };
    let loops = amplifier && job.kind != "comparator";
    let bench = |rig: &mut PinRig, rails: &Rails| if amplifier { check(rig, net, names, rails, open.clone(), loops) } else { check_part(rig, net, names, rails, open.clone()) };
    let mut r = bench(rig, rails);
    // a difference: once more with narrow tolerances, which leave the two copies no other one than the network's own
    if r.as_ref().is_ok_and(|(c, _)| c.dc > MAX_DC_ERR || c.ac > MAX_AC_ERR) {
        match bench(rig, &Rails { tight: true, ..rails.clone() }) {
            Ok(t) => r = Ok(t),
            Err(e) if e.fatal || rig.dead => return Err(e),
            Err(_) => {}
        }
    }
    // an op-amp whose vendor model has no operating point with its output at the end: each amplifier with a feedback resistor (MAX4362)
    if loops && rails.links.is_empty() && !rig.dead && r.as_ref().is_err_and(|e| !e.fatal) {
        let labels = crate::ic::pin_labels(&crate::ic::header_comments_at(&job.path, job.line), names);
        let mut links = crate::ic::feedback_links(&labels);
        if let (true, Some(o)) = (links.is_empty(), rails.output) {
            links.push((o, rails.driven[1], 10e3));
        }
        if !links.is_empty() {
            r = bench(rig, &Rails { links, ..rails.clone() });
        }
    }
    match r {
        Ok(r) => Ok(Ok(Ok(r))),
        Err(e) if e.fatal || rig.dead => Err(e),
        Err(e) => Ok(Err(e)),
    }
}

impl Supplied {
    pub fn text(&self, names: &[String]) -> String {
        let pin = |k: usize| names.get(k).cloned().unwrap_or_else(|| (k + 1).to_string());
        let why = match self.open {
            Open::Hung => "the vendor model did not finish in ngspice".to_string(),
            Open::Unsolved(a, b) => format!("the vendor model alone has no operating point in ngspice (pins {} and {})", pin(a), pin(b)),
            Open::TwoStates(a, b) => format!("the vendor model alone has two states (pins {} and {})", pin(a), pin(b)),
        };
        format!("on its supplies at {} V{}: with them open {why}", self.rails.rails.iter().map(|r| fmt_v(r.1)).collect::<Vec<_>>().join(", "), if self.looped { ", and as a follower" } else { "" }) + if self.rails.links.is_empty() { "" } else { "; with the resistors its pins ask for" } + if self.rails.tight { "; with narrow tolerances" } else { "" }
    }
}

/// What the vendor model alone does on the pair sweep: None when it solves everywhere and to one state, so the network is at fault.
pub(super) fn open_state(rig: &mut PinRig, net: &Network, vmax: f64, r: f64) -> Result<Option<Open>, NgFail> {
    if let Some((a, b)) = held::open_unsolved(rig, net, vmax, r)? {
        return Ok(Some(Open::Unsolved(a, b)));
    }
    for (a, b) in bench_pairs(net, pairs(net, MAX_PAIRS).0) {
        if two_states(rig, net, a, b, vmax, r, 1e9)? {
            return Ok(Some(Open::TwoStates(a, b)));
        }
    }
    Ok(None)
}

/// One run of both copies. `ac`: the pin excited; `looped`: the inverting input on the output through [`IN_R`] instead of on its source.
fn run(rig: &mut PinRig, net: &Network, rails: &Rails, ac: Option<usize>, looped: bool, bias: Option<(usize, f64)>, ana: &str) -> Result<Plot, NgFail> {
    run_at(rig, net, rails, None, ac, looped, bias, ana)
}

/// [`run`] with every input at `level` instead of around mid-supply.
#[allow(clippy::too_many_arguments)]
fn run_at(rig: &mut PinRig, net: &Network, rails: &Rails, level: Option<f64>, ac: Option<usize>, looped: bool, bias: Option<(usize, f64)>, ana: &str) -> Result<Plot, NgFail> {
    let ground = |k: usize| rails.grounds.contains(&k);
    let mut src: Vec<(char, String)> = spice_subckt(net, "md1_equiv_net").into_iter().map(|l| ('q', l)).collect();
    let feedback = looped.then(|| (rails.output.unwrap_or(0), rails.driven[1]));
    for k in (0..net.npins).filter(|&k| !ground(k)) {
        let rail = rails.rails.iter().find(|r| r.0 == k).map(|r| r.1);
        let input = rails.driven.contains(&k) || rails.held.iter().any(|h| h.0 == k);
        let rest = match rails.driven.iter().position(|&d| d == k) {
            _ if net.heat.contains(&k) => 25.0,
            Some(n) => level.unwrap_or(rails.mid() + if n % 2 == 0 { 0.01 } else { -0.01 }),
            None => rail.or_else(|| rails.held.iter().find(|h| h.0 == k).map(|h| h.1)).unwrap_or(rails.mid()),
        };
        let v = bias.filter(|b| b.0 == k).map_or(rest, |b| b.1);
        src.push((' ', format!("v{k} x{k} 0 dc {}{}", spnum(v), if ac == Some(k) { " ac 1" } else { "" })));
        for c in ['p', 'q'] {
            let r = if rail.is_some() || net.heat.contains(&k) { 1e-3 } else if input { IN_R } else { PIN_R };
            match feedback {
                Some((o, n)) if n == k => src.push((c, format!("vm{c}{k} {c}{o} y{c}{k} 0"))),
                _ => src.push((c, format!("vm{c}{k} x{k} y{c}{k} 0"))),
            }
            src.push((c, format!("rm{c}{k} y{c}{k} {c}{k} {}", spnum(r))));
        }
    }
    if rails.tight {
        src.push((' ', supply::TIGHT.into()));
    }
    for (n, (a, b, r)) in rails.links.iter().enumerate() {
        for c in ['p', 'q'] {
            let node = |k: usize| if ground(k) { "0".to_string() } else { format!("{c}{k}") };
            src.push((c, format!("rln{c}{n} {} {} {}", node(*a), node(*b), spnum(*r))));
        }
    }
    let nodes = |side: &str| -> Vec<String> { (0..net.npins).map(|k| if ground(k) { "0".to_string() } else { format!("{side}{k}") }).collect() };
    src.push(('q', format!("xeq {} md1_equiv_net", nodes("q").join(" "))));
    rig.nodes = nodes("p");
    let o = rig.run_pair("network supplied", &src, ana);
    rig.nodes = vec!["0".into(); net.npins];
    o
}

/// The worst deviation of every pin current of one run into `out`, each against its own largest value in the run.
fn compare(p: &Plot, net: &Network, rails: &Rails, names: &[String], what: &str, ac: bool, out: &mut Checked) -> Result<(), NgFail> {
    for k in (0..net.npins).filter(|k| !rails.grounds.contains(k)) {
        let (np, nq) = (format!("i(vmp{k})"), format!("i(vmq{k})"));
        let missing = || nofail("no pin currents on the supplied bench");
        let pin = names.get(k).cloned().unwrap_or_else(|| (k + 1).to_string());
        if ac {
            let mag = |c: &(f64, f64)| c.0.hypot(c.1);
            let (Some(x), Some(y)) = (p.cget(&np), p.cget(&nq)) else { return Err(missing()) };
            let m = x.iter().map(mag).fold(0.0_f64, f64::max);
            for (x, y) in x.iter().zip(y) {
                out.ac = out.ac.max(mag(&(y.0 - x.0, y.1 - x.1)) / (mag(x) + 1e-3 * m + 1e-12));
            }
        } else {
            let (Some(x), Some(y)) = (p.get(&np), p.get(&nq)) else { return Err(missing()) };
            let m = x.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
            for (i, (x, y)) in x.iter().zip(y).enumerate() {
                let e = (y - x).abs() / (x.abs() + 1e-9 + 1e-3 * m);
                if e > out.dc {
                    out.dc = e;
                    out.worst = format!("current of pin {pin}, {what} at {:.4} V", p.x.get(i).copied().unwrap_or(0.0));
                }
            }
        }
    }
    Ok(())
}

/// Every pin that is no supply swept over the supply range, the non-inverting input also 20 mV around the inverting one, and 1 kHz to 100 MHz
/// from every pin. `loops`: then the output on the inverting input, the other input over the supply range, and 1 Hz to 100 MHz from it.
pub(super) fn check(rig: &mut PinRig, net: &Network, names: &[String], rails: &Rails, open: Open, loops: bool) -> Result<(Checked, Supplied), NgFail> {
    let signals: Vec<usize> = (0..net.npins).filter(|k| !rails.grounds.contains(k) && !net.heat.contains(k) && !rails.rails.iter().any(|r| r.0 == *k)).collect();
    let v: Vec<f64> = rails.rails.iter().map(|r| r.1).chain([rails.mid()]).chain(rails.grounds.first().map(|_| 0.0)).collect();
    let (lo, hi) = (v.iter().copied().fold(f64::INFINITY, f64::min), v.iter().copied().fold(f64::NEG_INFINITY, f64::max));
    let mut out = Checked { pairs: signals.len(), all_pairs: signals.len(), vmax: rails.span(), bench_r: IN_R, ..Default::default() };
    let pin = |k: usize| names.get(k).cloned().unwrap_or_else(|| (k + 1).to_string());
    let sweep = |k: usize, lo: f64, hi: f64| format!(".dc v{k} {} {} {}", spnum(lo), spnum(hi), spnum((hi - lo) / 100.0));
    for &k in &signals {
        let p = run(rig, net, rails, None, false, None, &sweep(k, lo, hi))?;
        compare(&p, net, rails, names, &format!("pin {} swept", pin(k)), false, &mut out)?;
        let p = run(rig, net, rails, Some(k), false, None, ".ac dec 2 1k 100meg")?;
        compare(&p, net, rails, names, "", true, &mut out)?;
    }
    let (inp, inn) = (rails.driven[0], rails.driven[1]);
    let trip = rails.mid() - 0.01;
    let p = run(rig, net, rails, None, false, None, &sweep(inp, trip - 0.02, trip + 0.02))?;
    compare(&p, net, rails, names, &format!("pin {} swept around pin {}", pin(inp), pin(inn)), false, &mut out)?;
    let looped = loops && rails.output.is_some();
    if looped {
        let p = run(rig, net, rails, None, true, None, &sweep(inp, lo, hi))?;
        compare(&p, net, rails, names, &format!("as a follower, pin {} swept", pin(inp)), false, &mut out)?;
        for bias in [rails.mid(), rails.mid() + 0.1 * (hi - lo), rails.mid() - 0.1 * (hi - lo)] {
            let p = run(rig, net, rails, Some(inp), true, Some((inp, bias)), ".ac dec 2 1 100meg")?;
            compare(&p, net, rails, names, "", true, &mut out)?;
        }
    }
    let mut points = vec![];
    for (looped, v) in [(false, trip - 0.05), (false, trip + 0.05)].into_iter().chain([-0.1, 0.0, 0.1].map(|f| (true, rails.mid() + f * (hi - lo)))).filter(|p| looped || !p.0) {
        let p = run(rig, net, rails, None, looped, Some((inp, v)), ".op")?;
        let at = |k: usize| if rails.grounds.contains(&k) { Some(0.0) } else { p.get(&format!("v(p{k})")).and_then(|v| v.first().copied()) };
        let volts = (0..net.npins).map(at).collect::<Option<Vec<f64>>>().ok_or_else(|| nofail("no pin voltages on the supplied bench"))?;
        points.push(Point { looped, high: false, bias: (inp, v), volts });
    }
    Ok((out, Supplied { open, rails: rails.clone(), looped, amplifier: true, points }))
}

/// The bench of a part that is no amplifier: with its inputs all low and then all high, every pin that is no supply swept over the supply range,
/// and 1 kHz to 100 MHz from every pin.
pub(super) fn check_part(rig: &mut PinRig, net: &Network, names: &[String], rails: &Rails, open: Open) -> Result<(Checked, Supplied), NgFail> {
    let signals: Vec<usize> = (0..net.npins).filter(|k| !rails.grounds.contains(k) && !net.heat.contains(k) && !rails.rails.iter().any(|r| r.0 == *k)).collect();
    let v: Vec<f64> = rails.rails.iter().map(|r| r.1).chain([rails.mid()]).chain(rails.grounds.first().map(|_| 0.0)).collect();
    let (lo, hi) = (v.iter().copied().fold(f64::INFINITY, f64::min), v.iter().copied().fold(f64::NEG_INFINITY, f64::max));
    let mut out = Checked { pairs: signals.len(), all_pairs: signals.len(), vmax: rails.span(), bench_r: IN_R, ..Default::default() };
    let pin = |k: usize| names.get(k).cloned().unwrap_or_else(|| (k + 1).to_string());
    let (low, high) = rails.levels();
    let mut points = vec![];
    for level in [low, high] {
        let state = if level == high { "high" } else { "low" };
        for &k in &signals {
            let p = run_at(rig, net, rails, Some(level), None, false, None, &format!(".dc v{k} {} {} {}", spnum(lo), spnum(hi), spnum((hi - lo) / 100.0)))?;
            compare(&p, net, rails, names, &format!("inputs {state}, pin {} swept", pin(k)), false, &mut out)?;
            let p = run_at(rig, net, rails, Some(level), Some(k), false, None, ".ac dec 2 1k 100meg")?;
            compare(&p, net, rails, names, "", true, &mut out)?;
        }
        let first = rails.driven[0];
        for v in [low, high] {
            let p = run_at(rig, net, rails, Some(level), None, false, Some((first, v)), ".op")?;
            let at = |k: usize| if rails.grounds.contains(&k) { Some(0.0) } else { p.get(&format!("v(p{k})")).and_then(|v| v.first().copied()) };
            let volts = (0..net.npins).map(at).collect::<Option<Vec<f64>>>().ok_or_else(|| nofail("no pin voltages on the supplied bench"))?;
            points.push(Point { looped: false, high: level == high, bias: (first, v), volts });
        }
    }
    Ok((out, Supplied { open, rails: rails.clone(), looped: false, amplifier: false, points }))
}

/// The bench circuit in the live engine, the first input at `v`, or on a 1 kHz sine of `amp` around it. `level`: the other inputs of a part
/// that is no amplifier.
fn live_doc(net: &Network, rails: &Rails, looped: bool, level: Option<f64>, v: f64, amp: Option<f64>) -> Value {
    let (mut parts, mut labels, mut x): (Vec<Value>, Vec<Value>, i64) = (vec![], vec![], 0);
    let mut place = |id: String, ty: &str, nets: Vec<String>, p: Value| {
        let mut pins = vec![];
        for n in nets {
            x += 2;
            if n == "0" {
                parts.push(json!({"id": format!("G{x}"), "type": "gnd", "pins": [[x, 0]]}));
            } else {
                labels.push(json!({"name": n, "at": [x, 0]}));
            }
            pins.push(json!([x, 0]));
        }
        parts.push(json!({"id": id, "type": ty, "pins": pins, "p": p}));
    };
    let ground = |k: usize| rails.grounds.contains(&k);
    let pin = |k: usize| if ground(k) { "0".to_string() } else { format!("P{k}") };
    let (inp, inn) = (rails.driven[0], rails.driven.get(1).copied().filter(|_| level.is_none()));
    for k in (0..net.npins).filter(|&k| !ground(k)) {
        let rail = rails.rails.iter().find(|r| r.0 == k).map(|r| r.1).or(net.heat.contains(&k).then_some(25.0));
        if let Some(v) = rail {
            place(format!("V{k}"), "vdc", vec![pin(k), "0".into()], json!({"v": v}));
            continue;
        }
        let held = rails.held.iter().find(|h| h.0 == k).map(|h| h.1);
        let to = if looped && inn == Some(k) { pin(rails.output.unwrap_or(0)) } else { format!("X{k}") };
        if to.starts_with('X') {
            match amp.filter(|_| k == inp) {
                Some(a) => place(format!("V{k}"), "vsin", vec![to.clone(), "0".into()], json!({"amp": a, "freq": 1000.0, "offset": v})),
                None => {
                    let input = level.filter(|_| rails.driven.contains(&k));
                    let rest = if k == inp { v } else if inn == Some(k) { rails.mid() - 0.01 } else { held.or(input).unwrap_or(rails.mid()) };
                    place(format!("V{k}"), "vdc", vec![to.clone(), "0".into()], json!({"v": rest}));
                }
            }
        }
        place(format!("R{k}"), "res", vec![to, pin(k)], json!({"r": if rails.driven.contains(&k) || held.is_some() { IN_R } else { PIN_R }}));
    }
    for (n, (a, b, r)) in rails.links.iter().enumerate() {
        place(format!("RLN{n}"), "res", vec![pin(*a), pin(*b)], json!({"r": r}));
    }
    let pinout: Vec<String> = (0..net.npins).map(|k| format!("P{k}:l")).collect();
    place("U".into(), "subckt", (0..net.npins).map(pin).collect(), json!({"pinout": pinout.join(" "), "model": "EQUIV", "equiv": equiv_value(net)}));
    json!({"bsc": 1, "name": "network smoke", "parts": parts, "wires": [], "labels": labels, "sim": {"dt": 1e-6, "speed": 1e-3}})
}

/// [`live_cost`] on the supplies: the live engine's pin voltages at the operating points of the vendor model, within the 2 % of the powered
/// check, then a 1 kHz sine timed.
pub(super) fn live(net: &Network, s: &Supplied) -> Result<LiveCost, FitError> {
    let t0 = std::time::Instant::now();
    let mut out = LiveCost::default();
    let first = |d: &[bs_engine::Diag]| d.first().map(|d| d.message.chars().take(120).collect::<String>()).unwrap_or_default();
    let (low, high) = s.rails.levels();
    for Point { looped, high: up, bias: (pin, v), volts: want } in &s.points {
        let at = format!("with {v:.3} V on {}{}", if s.amplifier { "the non-inverting input".to_string() } else { format!("pin {}, the other inputs {}", pin + 1, if *up { "high" } else { "low" }) }, if *looped { " as a follower" } else { "" });
        let level = (!s.amplifier).then_some(if *up { high } else { low });
        let doc = live_doc(net, &s.rails, *looped, level, *v, None).to_string();
        let c = bs_engine::load(&doc).map_err(|d| format!("the live engine refuses the record: {}", first(&d)))?;
        let op = bs_engine::analysis::op(&c).inspect_err(|_| crate::ic::opamp_debug(&format!("supplied live {doc}"))).map_err(|d| format!("the live engine finds no operating point {at}: {}", first(&d)))?;
        out.ops += 1;
        out.shunt |= op.diags.iter().any(|d| d.code == "W_GMIN_SHUNT");
        for (k, x) in want.iter().enumerate().filter(|(k, _)| !s.rails.grounds.contains(k)) {
            let y = op.net_names.iter().position(|n| n == &format!("P{k}")).map(|i| op.node_v[i]).unwrap_or(f64::NAN);
            let e = (y - x).abs() / (x.abs() + 0.01 * s.rails.span());
            if !(e <= MAX_POWERED_ERR) {
                crate::ic::opamp_debug(&format!("supplied live {doc}"));
                return Err(format!("the live engine has {y:.4} V on pin {} {at}, the vendor model {x:.4} V", k + 1).into());
            }
        }
    }
    out.ms = t0.elapsed().as_secs_f64() * 1000.0;
    // the part as it stands in a drawing before its supplies are wired
    let equiv = equiv_value(net);
    let mut found = 0;
    for v in [2.0, -2.0] {
        let other = s.rails.driven.get(1).copied().unwrap_or(s.rails.rails[0].0);
        let doc = smoke_doc(net, &equiv, s.rails.driven[0], other, false, v).to_string();
        found += bs_engine::load(&doc).is_ok_and(|c| bs_engine::analysis::op(&c).is_ok()) as usize;
    }
    out.open = Some((found, 2));
    match bs_engine::load(&live_doc(net, &s.rails, s.looped, (!s.amplifier).then_some(low), s.rails.mid(), Some(if s.amplifier { 0.1 } else { 0.5 } * s.rails.span())).to_string()) {
        Ok(c) => live_steps(&c, "on its supplies", &mut out),
        Err(d) => out.tran_note = Some(format!("the live engine refuses the transient circuit: {}", first(&d))),
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An op-amp with a latch on its inputs that only works without supply voltage: two states with the supply pins open.
    const AMP: &str = "* NOOP: INP non-inverting input, INN inverting input, VCC positive supply, VEE negative supply, OUT output
.subckt NOOP INP INN VCC VEE OUT
RIN INP INN 1meg
RQ VCC VEE 10k
BL s 0 V=(V(VCC,VEE)<1) ? tanh(3*V(t)+V(INP,INN)) : 0
RL1 s t 1k
RL2 t 0 1meg
BI INP INN I=1e-5*V(s)
G1 0 x INP INN 2.3m
RX x 0 1meg
CX x 0 10p
DP x VCC DX
DN VEE x DX
E1 o 0 x 0 1
RO o OUT 50
.model DX D(IS=1e-15)
.ends
";

    /// MAX9918: a shut-down pin that stops the part when it is high, or open.
    #[test]
    fn a_part_that_a_high_shutdown_pin_stops_is_compared_with_the_pin_low() {
        bs_ngspice::require_ngspice!();
        let dir = std::env::temp_dir().join(format!("bs-network-shutdown-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let text = AMP.replace("VEE OUT\nRIN", "VEE OUT SHDN\nRIN").replace("G1 0 x INP INN 2.3m", "RS SHDN 0 1meg\nB1 0 x I=2.3m*V(INP,INN)*(0.5-0.5*tanh(4*(V(SHDN,VEE)-2)))");
        let file = dir.join("a.lib");
        std::fs::write(&file, &text).unwrap();
        let job = EquivJob { id: "NOOP".into(), mpn: "NOOP".into(), kind: "opamp".into(), path: file, line: 2, native_only: false, mode: SUPPLIED_MODE.into() };
        let d = super::super::tests::deck(&text);
        let mut rig = PinRig { deck: &d, mode: crate::ng::Mode::Ltpsa, model: "NOOP".into(), nodes: vec!["0".into(); 6], timeout: std::time::Duration::from_secs(30), dead: false, params: vec![], gentle: false };
        let names = ["INP", "INN", "VCC", "VEE", "OUT", "SHDN"].map(String::from);
        let mut why = None;
        let o = try_network(&job, &mut rig, &names, &mut why).unwrap_or_else(|e| panic!("{}", e.message)).unwrap_or_else(|| panic!("{why:?}"));
        assert!(!o.over_limit && o.detail.contains("on its supplies at 5.0, -5.0 V"), "{} {}", o.err, o.detail);
        // the powered check has the same supplies and the same shut-down level, with both inputs driven
        assert!(o.detail.contains("powered check at 5.0, -5.0 V on VCC, VEE (2 driven inputs"), "{}", o.detail);
        // the supplies of the class come after the first two, a 5 V part among them
        let all = more_amplifier_rails(&job, &names);
        assert!(all.iter().any(|r| r.grounds == vec![3] && r.rails == vec![(2, 5.0)]), "{all:?}");
        std::fs::remove_dir_all(&dir).ok();
    }

    fn res(net: &mut Network, was: f64, now: f64) {
        let u = net.units.iter_mut().find(|u| u.ty == "res" && u.p.get("r").and_then(|v| v.as_f64()) == Some(was)).unwrap();
        u.p.insert("r".into(), json!(now));
    }

    #[test]
    fn an_amplifier_with_two_states_with_open_supplies_is_compared_on_them() {
        bs_ngspice::require_ngspice!();
        let dir = std::env::temp_dir().join(format!("bs-network-supplied-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let run = |text: &str, mode: &str, plant: Option<fn(&mut Network)>| {
            let file = dir.join("a.lib");
            std::fs::write(&file, text).unwrap();
            let job = EquivJob { id: "NOOP".into(), mpn: "NOOP".into(), kind: "opamp".into(), path: file, line: 2, native_only: false, mode: mode.into() };
            let d = super::super::tests::deck(text);
            let mut rig = PinRig { deck: &d, mode: crate::ng::Mode::Ltpsa, model: "NOOP".into(), nodes: vec!["0".into(); 5], timeout: std::time::Duration::from_secs(30), dead: false, params: vec![], gentle: false };
            let names = ["INP", "INN", "VCC", "VEE", "OUT"].map(String::from);
            let mut why = None;
            MUTATE.with(|m| *m.borrow_mut() = plant);
            let o = try_network(&job, &mut rig, &names, &mut why);
            MUTATE.with(|m| *m.borrow_mut() = None);
            (o.unwrap_or_else(|e| panic!("{mode}: {}", e.message)), why.unwrap_or_default())
        };
        // on its supplies the vendor's own network is right, also as a follower and in the live engine
        let (o, why) = run(AMP, SUPPLIED_MODE, None);
        let o = o.unwrap_or_else(|| panic!("{why}"));
        assert!(!o.over_limit && o.err < 0.5, "{} {}", o.err, o.detail);
        assert!(o.detail.contains("on its supplies at 5.0, -5.0 V, and as a follower: with them open the vendor model alone has two states"), "{}", o.detail);
        assert!(o.detail.contains("live engine: 5 operating points"), "{}", o.detail);
        assert!(o.detail.contains("with its supplies open the live engine finds 2 of 2 operating points"), "{}", o.detail);
        // one wrong value anywhere is over the limit: the output resistor, the gain, the supply current, the bandwidth
        let plants: [(&str, fn(&mut Network)); 4] = [
            ("output resistor", |n| res(n, 50.0, 500.0)),
            ("gain", |n| res(n, 1e6, 0.9e6)),
            ("supply current", |n| res(n, 1e4, 1.03e4)),
            ("bandwidth", |n| {
                let u = n.units.iter_mut().find(|u| u.ty == "cap").unwrap();
                u.p.insert("c".into(), json!(11e-12));
            }),
        ];
        for (what, plant) in plants {
            let (o, why) = run(AMP, SUPPLIED_MODE, Some(plant));
            assert!(o.as_ref().map_or(why.starts_with("network-live"), |o| o.over_limit), "{what}: {why} {:?}", o.map(|o| (o.err, o.detail)));
        }
        // a model that solves with its supplies open stays with the pair sweep
        let (o, why) = run(&AMP.replace("tanh(3*V(t)", "tanh(0.3*V(t)"), SUPPLIED_MODE, None);
        assert!(o.is_none() && why.starts_with("network-supplied: with its supplies open the vendor model has one operating point"), "{why}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_gate_driver_with_two_states_with_open_supplies_is_compared_on_them() {
        bs_ngspice::require_ngspice!();
        let text = ".subckt DRV A VDD GND OUT
RA A GND 100k
RQ VDD GND 10k
BL s 0 V=(V(VDD,GND)<1) ? tanh(3*V(t)+V(A,GND)) : 0
RL1 s t 1k
RL2 t 0 1meg
BI A GND I=1e-5*V(s)
BO o GND V=0.5*V(VDD,GND)*(1+tanh(8*(V(A,GND)-0.4*V(VDD,GND))))
RO o OUT 7
CO OUT GND 10p
.ends
";
        let names = ["A", "VDD", "GND", "OUT"].map(String::from);
        assert!(has_supplies("", "DRV", &names) && !has_supplies("", "TRI", &["A", "G", "K"].map(String::from)) && !has_supplies("", "BUF", &["VCC", "GND", "OUT"].map(String::from)));
        let d = super::super::tests::deck(text);
        let run = |plant: Option<fn(&mut Network)>| {
            let job = EquivJob { id: "DRV".into(), mpn: "DRV".into(), kind: "other".into(), path: "none".into(), line: 1, native_only: false, mode: SUPPLIED_MODE.into() };
            let mut rig = PinRig { deck: &d, mode: crate::ng::Mode::Ltpsa, model: "DRV".into(), nodes: vec!["0".into(); 4], timeout: std::time::Duration::from_secs(30), dead: false, params: vec![], gentle: false };
            let mut why = None;
            MUTATE.with(|m| *m.borrow_mut() = plant);
            let o = try_network(&job, &mut rig, &names, &mut why);
            MUTATE.with(|m| *m.borrow_mut() = None);
            (o.unwrap_or_else(|e| panic!("{}", e.message)), why.unwrap_or_default())
        };
        let (o, why) = run(None);
        let o = o.unwrap_or_else(|| panic!("{why}"));
        assert!(!o.over_limit && o.err < 0.5, "{} {}", o.err, o.detail);
        assert!(o.detail.contains("on its supplies at 5.0 V: with them open the vendor model alone has two states") && o.detail.contains("driven input"), "{}", o.detail);
        let plants: [(&str, fn(&mut Network)); 3] = [("output resistor", |n| res(n, 7.0, 70.0)), ("supply current", |n| res(n, 1e4, 1.03e4)), ("input resistor", |n| res(n, 1e5, 1.1e5))];
        for (what, plant) in plants {
            let (o, why) = run(Some(plant));
            assert!(o.as_ref().map_or(why.starts_with("network-live"), |o| o.over_limit), "{what}: {why} {:?}", o.map(|o| (o.err, o.detail)));
        }
    }
}
